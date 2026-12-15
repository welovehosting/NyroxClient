//! Nyrox Client launcher core: downloads vanilla Minecraft and launches it
//! with a premium (Microsoft) or offline account.
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha1::{Digest, Sha1};
use std::{collections::HashMap, fs, path::{Path, PathBuf}, process::Command, sync::OnceLock, thread, time::Duration};

pub type R<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

static LOG: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
static DEVICE: std::sync::Mutex<Option<(String, String)>> = std::sync::Mutex::new(None);
pub fn push(s: String) { LOG.lock().unwrap().push(s); }
pub fn drain() -> Vec<String> { std::mem::take(&mut *LOG.lock().unwrap()) }
pub fn device() -> Option<(String, String)> { DEVICE.lock().unwrap().clone() }
macro_rules! log { ($($a:tt)*) => { push(format!($($a)*)) } }

#[derive(Serialize, Deserialize, Default)]
pub struct Store {
    pub refresh_token: Option<String>, pub premium_verified: bool,
    #[serde(default)] pub client_id: String, #[serde(default)] pub name: String,
    #[serde(default)] pub ram: u32, #[serde(default)] pub java: String,
    #[serde(default)] pub version: String, #[serde(default)] pub offline: bool,
}
struct Session { name: String, uuid: String, token: String, user_type: &'static str }

fn root() -> PathBuf { dirs::data_dir().expect("no data dir").join("NyroxClient") }
fn http() -> &'static reqwest::blocking::Client {
    static C: OnceLock<reqwest::blocking::Client> = OnceLock::new();
    C.get_or_init(|| reqwest::blocking::Client::builder().user_agent("NyroxClient/0.1").timeout(Duration::from_secs(120)).build().unwrap())
}
fn store_path() -> PathBuf { root().join("account.json") }
pub fn load_store() -> Store { fs::read(store_path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default() }
pub fn save_store(s: &Store) -> R<()> { fs::create_dir_all(root())?; fs::write(store_path(), serde_json::to_vec_pretty(s)?)?; Ok(()) }

// ---------- downloads ----------
fn fetch(url: &str, path: &Path, sha1: Option<&str>) -> R<()> {
    if path.exists() { return Ok(()); }
    fs::create_dir_all(path.parent().unwrap())?;
    let bytes = http().get(url).send()?.error_for_status()?.bytes()?;
    if let Some(h) = sha1 {
        if format!("{:x}", Sha1::digest(&bytes)) != h { return Err(format!("checksum mismatch: {url}").into()); }
    }
    let tmp = path.with_extension("part");
    fs::write(&tmp, &bytes)?;
    fs::rename(tmp, path)?;
    Ok(())
}
fn get_json(url: &str) -> R<Value> { Ok(http().get(url).send()?.error_for_status()?.json()?) }

// ---------- rules ----------
fn os_name() -> &'static str { if cfg!(windows) { "windows" } else if cfg!(target_os = "macos") { "osx" } else { "linux" } }
fn arch() -> &'static str { if cfg!(target_arch = "x86_64") { "x86_64" } else if cfg!(target_arch = "aarch64") { "arm64" } else { "x86" } }
fn allowed(rules: Option<&Value>) -> bool {
    let Some(rules) = rules.and_then(|r| r.as_array()) else { return true };
    let mut ok = false;
    for r in rules {
        let mut m = r.get("features").is_none(); // feature-gated rules (demo, custom resolution) stay off
        if let Some(os) = r.get("os") {
            if let Some(n) = os["name"].as_str() { m &= n == os_name(); }
            if let Some(a) = os["arch"].as_str() { m &= a == arch(); }
        }
        if m { ok = r["action"] == "allow"; }
    }
    ok
}
fn expand(a: &Value, vars: &HashMap<&str, String>, out: &mut Vec<String>) {
    match a {
        Value::String(s) => { let mut s = s.clone(); for (k, v) in vars { s = s.replace(&format!("${{{k}}}"), v); } out.push(s); }
        Value::Object(o) => if allowed(o.get("rules")) { expand(&o["value"], vars, out) },
        Value::Array(arr) => arr.iter().for_each(|x| expand(x, vars, out)),
        _ => {}
    }
}

// ---------- game files ----------
fn prepare(version: &str) -> R<(Value, Vec<PathBuf>)> {
    let r = root();
    let manifest = get_json("https://piston-meta.mojang.com/mc/game/version_manifest_v2.json")?;
    let entry = manifest["versions"].as_array().unwrap().iter().find(|v| v["id"] == version)
        .ok_or_else(|| format!("Minecraft version {version} not found"))?;
    let vjson = r.join("versions").join(version).join(format!("{version}.json"));
    fetch(entry["url"].as_str().unwrap(), &vjson, entry["sha1"].as_str())?;
    let v: Value = serde_json::from_slice(&fs::read(&vjson)?)?;

    let c = &v["downloads"]["client"];
    let jar = r.join("versions").join(version).join(format!("{version}.jar"));
    log!("Checking client...");
    fetch(c["url"].as_str().unwrap(), &jar, c["sha1"].as_str())?;

    let mut libs: Vec<(String, PathBuf, String)> = vec![];
    for l in v["libraries"].as_array().unwrap() {
        if !allowed(l.get("rules")) { continue; }
        let a = &l["downloads"]["artifact"];
        if let (Some(p), Some(u)) = (a["path"].as_str(), a["url"].as_str()) {
            libs.push((u.into(), r.join("libraries").join(p), a["sha1"].as_str().unwrap_or("").into()));
        }
    }
    log!("Checking {} libraries...", libs.len());
    libs.par_iter().try_for_each(|(u, p, h)| fetch(u, p, Some(h.as_str()).filter(|h| !h.is_empty())))?;

    let ai = &v["assetIndex"];
    let idx = r.join("assets").join("indexes").join(format!("{}.json", ai["id"].as_str().unwrap()));
    fetch(ai["url"].as_str().unwrap(), &idx, ai["sha1"].as_str())?;
    let index: Value = serde_json::from_slice(&fs::read(&idx)?)?;
    let objs: Vec<String> = index["objects"].as_object().unwrap().values().map(|o| o["hash"].as_str().unwrap().to_string()).collect();
    log!("Checking {} assets (first run takes a while)...", objs.len());
    objs.par_iter().try_for_each(|h| {
        let p = r.join("assets").join("objects").join(&h[..2]).join(h);
        fetch(&format!("https://resources.download.minecraft.net/{}/{}", &h[..2], h), &p, Some(h))
    })?;

    let mut cp: Vec<PathBuf> = libs.into_iter().map(|l| l.1).collect();
    cp.push(jar);
    Ok((v, cp))
}

// ---------- accounts ----------
fn offline_session(name: &str) -> R<Session> {
    if !(3..=16).contains(&name.len()) || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Err("Name must be 3-16 characters: letters, digits, underscore".into());
    }
    let mut h = md5::compute(format!("OfflinePlayer:{name}")).0;
    h[6] = (h[6] & 0x0f) | 0x30;
    h[8] = (h[8] & 0x3f) | 0x80;
    Ok(Session { name: name.into(), uuid: h.iter().map(|b| format!("{b:02x}")).collect(), token: "0".into(), user_type: "legacy" })
}

const SCOPE: &str = "XboxLive.signin offline_access";
fn ms_token(cid: &str, store: &mut Store) -> R<String> {
    let tok = "https://login.microsoftonline.com/consumers/oauth2/v2.0/token";
    if let Some(rt) = store.refresh_token.clone() {
        let res: Value = http().post(tok).form(&[("client_id", cid), ("grant_type", "refresh_token"), ("refresh_token", rt.as_str()), ("scope", SCOPE)]).send()?.json()?;
        if let Some(a) = res["access_token"].as_str() {
            store.refresh_token = res["refresh_token"].as_str().map(String::from).or(Some(rt));
            return Ok(a.into());
        }
    }
    let d: Value = http().post("https://login.microsoftonline.com/consumers/oauth2/v2.0/devicecode").form(&[("client_id", cid), ("scope", SCOPE)]).send()?.json()?;
    let code = d["device_code"].as_str().ok_or_else(|| format!("Device code failed: {d}"))?;
    *DEVICE.lock().unwrap() = Some((d["verification_uri"].as_str().unwrap_or("").into(), d["user_code"].as_str().unwrap_or("").into()));
    log!("Waiting for Microsoft sign-in...");
    let mut wait = d["interval"].as_u64().unwrap_or(5);
    loop {
        thread::sleep(Duration::from_secs(wait));
        let res: Value = http().post(tok).form(&[("client_id", cid), ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"), ("device_code", code)]).send()?.json()?;
        if let Some(a) = res["access_token"].as_str() {
            store.refresh_token = res["refresh_token"].as_str().map(String::from);
            *DEVICE.lock().unwrap() = None;
            return Ok(a.into());
        }
        match res["error"].as_str() {
            Some("authorization_pending") => {}
            Some("slow_down") => wait += 5,
            e => return Err(format!("Login failed: {}", e.unwrap_or("unknown")).into()),
        }
    }
}

fn premium_session(store: &mut Store) -> R<Session> {
    let cid = std::env::var("NYROX_CLIENT_ID").ok().filter(|s| !s.is_empty())
        .or(option_env!("NYROX_CLIENT_ID").map(String::from))
        .or(Some(store.client_id.clone()).filter(|s| !s.is_empty()))
        .ok_or("Enter your Azure client ID in Settings")?;
    let ms = ms_token(&cid, store)?;
    let post = |url: &str, body: Value| -> R<Value> { Ok(http().post(url).json(&body).send()?.json()?) };
    let xbl = post("https://user.auth.xboxlive.com/user/authenticate", json!({
        "Properties": {"AuthMethod": "RPS", "SiteName": "user.auth.xboxlive.com", "RpsTicket": format!("d={ms}")},
        "RelyingParty": "http://auth.xboxlive.com", "TokenType": "JWT"}))?;
    let xsts = post("https://xsts.auth.xboxlive.com/xsts/authorize", json!({
        "Properties": {"SandboxId": "RETAIL", "UserTokens": [xbl["Token"]]},
        "RelyingParty": "rp://api.minecraftservices.com/", "TokenType": "JWT"}))?;
    if let Some(x) = xsts.get("XErr") { return Err(format!("Xbox error {x} (2148916233 = no Xbox profile on this Microsoft account)").into()); }
    let uhs = xsts["DisplayClaims"]["xui"][0]["uhs"].as_str().ok_or("missing Xbox user hash")?;
    let mc = post("https://api.minecraftservices.com/authentication/login_with_xbox", json!({
        "identityToken": format!("XBL3.0 x={};{}", uhs, xsts["Token"].as_str().unwrap_or(""))}))?;
    let token = mc["access_token"].as_str().ok_or_else(|| format!("Minecraft login failed: {mc}"))?;
    let resp = http().get("https://api.minecraftservices.com/minecraft/profile").bearer_auth(token).send()?;
    if resp.status().as_u16() == 404 { return Err("This Microsoft account does not own Minecraft: Java Edition".into()); }
    let p: Value = resp.error_for_status()?.json()?;
    store.premium_verified = true;
    save_store(store)?;
    Ok(Session { name: p["name"].as_str().unwrap_or("Player").into(), uuid: p["id"].as_str().unwrap_or("").into(), token: token.into(), user_type: "msa" })
}

// ---------- launch ----------
fn launch(v: &Value, cp: &[PathBuf], s: &Session, java: &str, ram: u32, version: &str) -> R<()> {
    let r = root();
    let game_dir = r.join("instances").join(version);
    let natives = r.join("natives").join(version);
    fs::create_dir_all(&game_dir)?;
    fs::create_dir_all(&natives)?;
    let sep = if cfg!(windows) { ";" } else { ":" };
    let vars: HashMap<&str, String> = HashMap::from([
        ("auth_player_name", s.name.clone()), ("auth_uuid", s.uuid.clone()), ("auth_access_token", s.token.clone()),
        ("user_type", s.user_type.into()), ("clientid", String::new()), ("auth_xuid", String::new()),
        ("version_name", version.into()), ("version_type", v["type"].as_str().unwrap_or("release").into()),
        ("game_directory", game_dir.display().to_string()), ("assets_root", r.join("assets").display().to_string()),
        ("assets_index_name", v["assetIndex"]["id"].as_str().unwrap_or("").into()),
        ("natives_directory", natives.display().to_string()), ("library_directory", r.join("libraries").display().to_string()),
        ("classpath", cp.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(sep)),
        ("classpath_separator", sep.into()), ("launcher_name", "NyroxClient".into()), ("launcher_version", "0.1.0".into()),
    ]);
    let args = v.get("arguments").ok_or("This version uses the legacy argument format (not supported)")?;
    let (mut jvm, mut game) = (vec![format!("-Xmx{ram}M")], vec![]);
    expand(&args["jvm"], &vars, &mut jvm);
    expand(&args["game"], &vars, &mut game);
    log!("Launching Minecraft {version} as {} ...", s.name);
    let mut cmd = Command::new(java);
    cmd.args(&jvm).arg(v["mainClass"].as_str().unwrap()).args(&game).current_dir(&game_dir);
    #[cfg(windows)]
    { use std::os::windows::process::CommandExt; cmd.creation_flags(0x08000000); }
    let status = cmd.status()
        .map_err(|e| format!("Could not start Java ('{java}'): {e}. Minecraft {version} needs Java {}.", v["javaVersion"]["majorVersion"]))?;
    if !status.success() { return Err(format!("Minecraft exited with {status}").into()); }
    Ok(())
}


pub fn save_settings(f: impl FnOnce(&mut Store)) -> R<()> { let mut st = load_store(); f(&mut st); save_store(&st) }

/// Full flow: sign in, download, launch. Blocks until the game exits.
pub fn play(version: &str, offline: Option<&str>, java: &str, ram: u32) -> R<()> {
    let mut store = load_store();
    let session = match offline {
        Some(name) => {
            if !store.premium_verified {
                return Err("Offline mode unlocks after you sign in once with a Minecraft: Java Edition license. Use Premium first.".into());
            }
            offline_session(name)?
        }
        None => { let s = premium_session(&mut store)?; save_store(&store)?; s }
    };
    let (v, cp) = prepare(version)?;
    launch(&v, &cp, &session, java, ram, version)
}
