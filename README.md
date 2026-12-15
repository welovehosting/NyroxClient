# Nyrox Launcher

Graphical launcher for Nyrox Client (Rust + egui). Downloads vanilla Minecraft (default 26.2, needs Java 25)
and launches it with a premium (Microsoft) or offline account.

## Get the .exe (automatic)
1. Create a GitHub repo and push this folder (keep `.github/workflows/build.yml`).
2. Optional: Settings -> Secrets and variables -> Actions -> New secret `NYROX_CLIENT_ID` = your Azure app ID
   (bakes it into the exe so players never type it).
3. The build runs on every push. Open Actions -> latest run -> Artifacts -> `NyroxClient-windows` -> `NyroxClient.exe`.
4. For a public download: `git tag v0.1.0 && git push --tags`. The exe is attached to GitHub Releases automatically.

## Build locally
Install Rust (rustup.rs) and run `cargo build --release` -> `target/release/nyrox-launcher.exe`.

## Premium login
Register an Azure app (personal accounts, public client flows ON) and request Minecraft API access at
https://aka.ms/AppRegInfo. Put the client ID in the launcher's Settings (or the secret above).

## Notes
- Offline mode unlocks after one successful premium login on that PC.
- Game files live in %APPDATA%\NyroxClient.
- Not done yet: automatic Java 25 download, Fabric + Nyrox mod, Nyrox account login.
