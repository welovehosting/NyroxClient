#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod core;
use eframe::egui::{self, Color32, RichText};
use std::{sync::{atomic::{AtomicBool, Ordering}, Arc}, thread, time::Duration};

const BANNER: &[u8] = include_bytes!("../nyrox-banner.png");
const VIOLET: Color32 = Color32::from_rgb(139, 44, 245);

struct App {
    version: String, name: String, offline: bool, ram: u32, java: String, client_id: String,
    log: Vec<String>, busy: Arc<AtomicBool>, opened: Option<String>,
}

impl App {
    fn new(cc: &eframe::CreationContext) -> Self {
        egui_extras::install_image_loaders(&cc.egui_ctx);
        let mut v = egui::Visuals::dark();
        v.panel_fill = Color32::from_rgb(7, 5, 13);
        v.selection.bg_fill = VIOLET;
        v.hyperlink_color = Color32::from_rgb(168, 85, 255);
        v.widgets.inactive.bg_fill = Color32::from_rgb(26, 16, 48);
        v.widgets.hovered.bg_fill = Color32::from_rgb(60, 30, 110);
        v.widgets.active.bg_fill = VIOLET;
        cc.egui_ctx.set_visuals(v);
        let s = core::load_store();
        App {
            version: if s.version.is_empty() { "26.2".into() } else { s.version },
            name: s.name, offline: s.offline, ram: if s.ram == 0 { 4096 } else { s.ram },
            java: if s.java.is_empty() { "java".into() } else { s.java }, client_id: s.client_id,
            log: vec!["Ready.".into()], busy: Arc::new(AtomicBool::new(false)), opened: None,
        }
    }

    fn play(&mut self) {
        let (version, name, offline, ram, java, cid) = (self.version.trim().to_string(), self.name.trim().to_string(),
            self.offline, self.ram, self.java.trim().to_string(), self.client_id.trim().to_string());
        let _ = core::save_settings(|s| { s.version = version.clone(); s.name = name.clone(); s.offline = offline; s.ram = ram; s.java = java.clone(); s.client_id = cid; });
        self.busy.store(true, Ordering::SeqCst);
        let busy = self.busy.clone();
        thread::spawn(move || {
            let r = core::play(&version, if offline { Some(name.as_str()) } else { None }, &java, ram);
            match r { Ok(()) => core::push("Game closed.".into()), Err(e) => core::push(format!("Error: {e}")) }
            busy.store(false, Ordering::SeqCst);
        });
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.log.extend(core::drain());
        let busy = self.busy.load(Ordering::SeqCst);
        if busy { ctx.request_repaint_after(Duration::from_millis(200)); }
        if let Some((url, _)) = core::device() {
            if self.opened.as_deref() != Some(url.as_str()) { ctx.open_url(egui::OpenUrl::new_tab(&url)); self.opened = Some(url); }
        } else { self.opened = None; }

        egui::CentralPanel::default().show(ctx, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
                ui.add(egui::Image::from_bytes("bytes://banner.png", BANNER).max_width(ui.available_width()).corner_radius(6.0));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.offline, false, "Premium (Microsoft)");
                    ui.selectable_value(&mut self.offline, true, "Offline");
                });
                if self.offline {
                    ui.add(egui::TextEdit::singleline(&mut self.name).hint_text("Player name (3-16 chars)").desired_width(260.0));
                }
                ui.horizontal(|ui| {
                    ui.label("Minecraft version");
                    ui.add(egui::TextEdit::singleline(&mut self.version).desired_width(90.0));
                    ui.label("RAM");
                    ui.add(egui::Slider::new(&mut self.ram, 1024..=16384).step_by(512.0).suffix(" MB"));
                });
                ui.collapsing("Settings", |ui| {
                    ui.label("Java 25 path (26.x needs Java 25)");
                    ui.text_edit_singleline(&mut self.java);
                    ui.label("Azure client ID (premium login)");
                    ui.text_edit_singleline(&mut self.client_id);
                });
                ui.add_space(6.0);
                let play = egui::Button::new(RichText::new(if busy { "Working..." } else { "PLAY" }).size(20.0).strong().color(Color32::WHITE))
                    .fill(VIOLET).min_size(egui::vec2(ui.available_width(), 44.0));
                if ui.add_enabled(!busy, play).clicked() { self.play(); }

                if let Some((url, code)) = core::device() {
                    ui.add_space(8.0);
                    egui::Frame::group(ui.style()).show(ui, |ui| {
                        ui.label("Sign in with Microsoft: open the link and enter this code");
                        ui.hyperlink(&url);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(&code).monospace().size(26.0).color(Color32::WHITE));
                            if ui.button("Copy").clicked() { ctx.copy_text(code.clone()); }
                        });
                    });
                }
                ui.add_space(8.0);
                egui::Frame::none().fill(Color32::from_rgb(17, 10, 31)).inner_margin(8.0).show(ui, |ui| {
                    egui::ScrollArea::vertical().max_height(150.0).stick_to_bottom(true).show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        for l in &self.log { ui.label(RichText::new(l).monospace().size(12.0)); }
                    });
                });
                ui.add_space(4.0);
                ui.small("Nyrox Client is not affiliated with Mojang or Microsoft. Made in Romania.");
            });
        });
    }
}

fn main() -> eframe::Result {
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([720.0, 760.0]).with_min_inner_size([560.0, 560.0]).with_title("Nyrox Client"),
        ..Default::default()
    };
    eframe::run_native("Nyrox Client", opts, Box::new(|cc| Ok(Box::new(App::new(cc)))))
}
