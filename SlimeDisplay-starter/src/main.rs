#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::Duration;
#[cfg(unix)]
use std::time::Instant;

use eframe::egui;

const BG: egui::Color32 = egui::Color32::from_rgb(0x13, 0x15, 0x13);
const PANEL: egui::Color32 = egui::Color32::from_rgb(0x19, 0x1c, 0x19);
const INSET: egui::Color32 = egui::Color32::from_rgb(0x0e, 0x10, 0x0e);
const LINE: egui::Color32 = egui::Color32::from_rgb(0x2d, 0x32, 0x2d);
const FG: egui::Color32 = egui::Color32::from_rgb(0xe2, 0xe6, 0xdf);
const MUTED: egui::Color32 = egui::Color32::from_rgb(0x84, 0x8c, 0x82);
const AMBER: egui::Color32 = egui::Color32::from_rgb(0xd9, 0x9b, 0x26);
const DANGER: egui::Color32 = egui::Color32::from_rgb(0xd9, 0x5b, 0x5b);

#[cfg(windows)]
fn is_windows_vdd_installed() -> bool {
    let vdd = slime_display_windows_vdd_manager::VddManager::new();
    !matches!(
        vdd.status(),
        Err(slime_display_windows_vdd_manager::VddError::NotInstalled)
    )
}

#[cfg(not(windows))]
fn is_windows_vdd_installed() -> bool {
    true
}

#[cfg(windows)]
fn disable_windows_vdd() {
    let vdd = slime_display_windows_vdd_manager::VddManager::new();
    if let Ok(info) = vdd.status() {
        if info.is_enabled {
            let _ = vdd.disable();
        }
    }
}

#[cfg(windows)]
fn ensure_vdd_settings_file(inf_dir: Option<&std::path::Path>) {
    let target_dir = std::path::Path::new(r"C:\VirtualDisplayDriver");
    let target_file = target_dir.join("vdd_settings.xml");
    if target_file.exists() {
        return;
    }

    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("vdd_settings.xml"));
        }
    }
    if let Some(dir) = inf_dir {
        candidates.push(dir.join("vdd_settings.xml"));
    }

    if let Some(source) = candidates.into_iter().find(|p| p.is_file()) {
        if std::fs::create_dir_all(target_dir).is_ok() {
            let _ = std::fs::copy(source, target_file);
        }
    }
}

#[cfg(windows)]
fn install_windows_vdd_from_inf(inf_path: &std::path::Path) -> Result<bool, String> {
    ensure_vdd_settings_file(inf_path.parent());
    let vdd = slime_display_windows_vdd_manager::VddManager::new();
    match vdd.install_driver(inf_path) {
        Ok(()) => Ok(false),
        Err(slime_display_windows_vdd_manager::VddError::RebootRequired) => Ok(true),
        Err(err) => Err(err.to_string()),
    }
}

#[cfg(windows)]
fn resolve_bundled_vdd_inf() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let inf = exe.parent()?.join("vdd").join("MttVDD.inf");
    inf.is_file().then_some(inf)
}

fn main() -> eframe::Result<()> {
    #[cfg(windows)]
    {
        let mut args = std::env::args_os();
        let _ = args.next();
        if let Some(flag) = args.next() {
            if flag == "--install-vdd" {
                let inf_path = args
                    .next()
                    .map(PathBuf::from)
                    .or_else(resolve_bundled_vdd_inf);
                let code = match inf_path {
                    Some(path) => match install_windows_vdd_from_inf(&path) {
                        Ok(_) => 0,
                        Err(_) => 1,
                    },
                    None => 1,
                };
                std::process::exit(code);
            }
        }
    }
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/logo.png"))
        .expect("invalid starter icon PNG");

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("SlimeDisplay Starter")
            .with_icon(icon)
            .with_inner_size([340.0, 340.0])
            .with_min_inner_size([340.0, 340.0])
            .with_max_inner_size([340.0, 340.0])
            .with_resizable(false),
        ..Default::default()
    };

    eframe::run_native(
        "SlimeDisplay Starter",
        options,
        Box::new(|cc| {
            configure_style(&cc.egui_ctx);
            Ok(Box::new(StarterApp::default()))
        }),
    )
}

fn configure_style(ctx: &egui::Context) {
    let mut style = (*ctx.style()).clone();
    style.visuals = egui::Visuals::dark();
    style.visuals.panel_fill = BG;
    style.visuals.window_fill = BG;
    style.visuals.extreme_bg_color = INSET;
    style.visuals.widgets.noninteractive.bg_fill = PANEL;
    style.visuals.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0_f32, LINE);
    style.visuals.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0_f32, FG);
    style.visuals.widgets.inactive.bg_fill = egui::Color32::from_rgb(0x23, 0x28, 0x23);
    style.visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(0x3a, 0x41, 0x3a));
    style.visuals.widgets.inactive.fg_stroke = egui::Stroke::new(1.0_f32, FG);
    style.visuals.widgets.hovered.bg_fill = egui::Color32::from_rgb(0x2a, 0x30, 0x2a);
    style.visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1.0_f32, AMBER);
    style.visuals.widgets.active.bg_fill = AMBER;
    style.visuals.widgets.active.fg_stroke = egui::Stroke::new(1.0_f32, BG);
    let radius = egui::Rounding::same(2.0);
    style.visuals.widgets.noninteractive.rounding = radius;
    style.visuals.widgets.inactive.rounding = radius;
    style.visuals.widgets.hovered.rounding = radius;
    style.visuals.widgets.active.rounding = radius;
    ctx.set_style(style);
}

struct StarterApp {
    port: String,
    token: String,
    show_token: bool,
    child: Option<Child>,
    status_text: String,
    is_error: bool,
    vdd_installed: bool,
}

impl Default for StarterApp {
    fn default() -> Self {
        Self {
            port: "8080".to_owned(),
            token: String::new(),
            show_token: false,
            child: None,
            status_text: "Ready".to_owned(),
            is_error: false,
            vdd_installed: is_windows_vdd_installed(),
        }
    }
}

impl Drop for StarterApp {
    fn drop(&mut self) {
        self.stop_server();
    }
}

impl StarterApp {
    fn is_running(&mut self) -> bool {
        let Some(child) = self.child.as_mut() else {
            return false;
        };
        match child.try_wait() {
            Ok(None) => true,
            Ok(Some(status)) => {
                self.child = None;
                self.status_text = format!("Exited ({status})");
                self.is_error = !status.success();
                false
            }
            Err(err) => {
                self.child = None;
                self.status_text = format!("Error: {err}");
                self.is_error = true;
                false
            }
        }
    }

    fn start_server(&mut self) {
        let port: u16 = match self.port.trim().parse() {
            Ok(p) if p > 0 => p,
            _ => {
                self.status_text = "Invalid port (1-65535)".to_owned();
                self.is_error = true;
                return;
            }
        };

        let token = self.token.trim();
        if token.is_empty() {
            self.status_text = "Token is required".to_owned();
            self.is_error = true;
            return;
        }

        let server_bin = resolve_server_binary();
        let mut cmd = Command::new(&server_bin);
        if let Some(parent) = server_bin.parent() {
            if !parent.as_os_str().is_empty() {
                cmd.current_dir(parent);
            }
        }
        cmd.env("SLIMEDISPLAY_HTTP_ADDR", format!("0.0.0.0:{port}"))
            .env("SLIMEDISPLAY_TOKEN", token)
            .env("RUST_LOG", "warn,slime_display_server=info")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());

        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        match cmd.spawn() {
            Ok(child) => {
                self.child = Some(child);
                self.status_text = format!("Running on :{port}");
                self.is_error = false;
            }
            Err(err) => {
                self.status_text = format!("Failed: {err}");
                self.is_error = true;
            }
        }
    }

    fn stop_server(&mut self) {
        if let Some(mut child) = self.child.take() {
            #[cfg(unix)]
            {
                let _ = Command::new("/bin/kill")
                    .args(["-INT", &child.id().to_string()])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
                let deadline = Instant::now() + Duration::from_secs(2);
                while Instant::now() < deadline {
                    match child.try_wait() {
                        Ok(Some(_)) => {
                            self.status_text = "Stopped".to_owned();
                            self.is_error = false;
                            return;
                        }
                        Ok(None) => std::thread::sleep(Duration::from_millis(50)),
                        Err(_) => break,
                    }
                }
            }
            let _ = child.kill();
            let _ = child.wait();
            self.status_text = "Stopped".to_owned();
            self.is_error = false;
        }
        #[cfg(windows)]
        disable_windows_vdd();
    }

    #[cfg(windows)]
    fn install_vdd(&mut self) {
        if let Some(inf_path) = resolve_bundled_vdd_inf() {
            match install_windows_vdd_from_inf(&inf_path) {
                Ok(reboot_required) => {
                    self.vdd_installed = is_windows_vdd_installed();
                    self.status_text = if reboot_required {
                        "VDD installed (reboot may be required)".to_owned()
                    } else {
                        "VDD installed".to_owned()
                    };
                    self.is_error = false;
                }
                Err(err) => {
                    self.status_text = format!("VDD install failed: {err}");
                    self.is_error = true;
                }
            }
            return;
        }

        let cmd = Command::new("cmd")
            .args([
                "/C",
                "start",
                "SlimeDisplay VDD Installer",
                "cmd",
                "/C",
                "winget install --id=VirtualDrivers.Virtual-Display-Driver -e --accept-package-agreements --accept-source-agreements || (echo. & echo winget failed or unavailable. Opening GitHub Releases... & start https://github.com/VirtualDrivers/Virtual-Display-Driver/releases/latest & pause)",
            ])
            .spawn();
        match cmd {
            Ok(_) => {
                self.status_text = "Installing VDD via winget...".to_owned();
                self.is_error = false;
            }
            Err(err) => {
                self.status_text = format!("VDD install failed: {err}");
                self.is_error = true;
            }
        }
    }

    fn open_console(&self) {
        let port = self.port.trim();
        let token = self.token.trim();
        let url = if token.is_empty() {
            format!("http://127.0.0.1:{port}/")
        } else {
            format!("http://127.0.0.1:{port}/?token={}", percent_encode(token))
        };
        #[cfg(windows)]
        let _ = Command::new("cmd").args(["/C", "start", "", &url]).spawn();
        #[cfg(target_os = "macos")]
        let _ = Command::new("open").arg(&url).spawn();
        #[cfg(all(not(windows), not(target_os = "macos")))]
        let _ = Command::new("xdg-open").arg(&url).spawn();
    }
}

impl eframe::App for StarterApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let running = self.is_running();
        if running {
            ctx.request_repaint_after(Duration::from_millis(500));
        }

        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(BG).inner_margin(16.0))
            .show(ctx, |ui| {
                ui.vertical(|ui| {
                    // Header
                    egui::Frame::none()
                        .fill(PANEL)
                        .stroke(egui::Stroke::new(1.0_f32, LINE))
                        .rounding(2.0)
                        .inner_margin(10.0)
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let led_color = if running { AMBER } else { MUTED };
                                let (rect, _) = ui.allocate_exact_size(
                                    egui::vec2(8.0, 8.0),
                                    egui::Sense::hover(),
                                );
                                ui.painter().circle_filled(rect.center(), 4.0, led_color);
                                ui.label(
                                    egui::RichText::new("SLIMEDISPLAY // STARTER")
                                        .monospace()
                                        .strong()
                                        .size(12.5)
                                        .color(FG),
                                );
                            });
                        });

                    ui.add_space(12.0);

                    // Form Card
                    egui::Frame::none()
                        .fill(PANEL)
                        .stroke(egui::Stroke::new(1.0_f32, LINE))
                        .rounding(2.0)
                        .inner_margin(14.0)
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());

                            ui.label(egui::RichText::new("PORT").monospace().size(11.0).color(MUTED));
                            ui.add_space(3.0);
                            ui.add_enabled(
                                !running,
                                egui::TextEdit::singleline(&mut self.port)
                                    .font(egui::TextStyle::Monospace)
                                    .desired_width(f32::INFINITY),
                            );

                            ui.add_space(10.0);

                            ui.horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new("TOKEN (PASSWORD)")
                                        .monospace()
                                        .size(11.0)
                                        .color(MUTED),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        let label = if self.show_token { "HIDE" } else { "SHOW" };
                                        if ui
                                            .add(egui::Button::new(
                                                egui::RichText::new(label).monospace().size(10.0),
                                            ))
                                            .clicked()
                                        {
                                            self.show_token = !self.show_token;
                                        }
                                    },
                                );
                            });
                            ui.add_space(3.0);
                            ui.add_enabled(
                                !running,
                                egui::TextEdit::singleline(&mut self.token)
                                    .password(!self.show_token)
                                    .font(egui::TextStyle::Monospace)
                                    .desired_width(f32::INFINITY),
                            );

                            ui.add_space(14.0);

                            ui.horizontal(|ui| {
                                if running {
                                    let stop_btn = egui::Button::new(
                                        egui::RichText::new("STOP")
                                            .monospace()
                                            .strong()
                                            .color(DANGER),
                                    )
                                    .fill(egui::Color32::from_rgb(0x26, 0x16, 0x16))
                                    .stroke(egui::Stroke::new(
                                        1.0_f32,
                                        egui::Color32::from_rgb(0x57, 0x2b, 0x2b),
                                    ))
                                    .min_size(egui::vec2(100.0, 32.0));
                                    if ui.add(stop_btn).clicked() {
                                        self.stop_server();
                                    }
                                } else {
                                    let start_btn = egui::Button::new(
                                        egui::RichText::new("START")
                                            .monospace()
                                            .strong()
                                            .color(BG),
                                    )
                                    .fill(AMBER)
                                    .stroke(egui::Stroke::new(1.0_f32, AMBER))
                                    .min_size(egui::vec2(100.0, 32.0));
                                    if ui.add(start_btn).clicked() {
                                        self.start_server();
                                    }
                                }

                                ui.add_space(6.0);

                                let open_btn = egui::Button::new(
                                    egui::RichText::new("OPEN CONSOLE").monospace().size(11.5),
                                )
                                .min_size(egui::vec2(ui.available_width(), 32.0));
                                if ui.add_enabled(running, open_btn).clicked() {
                                    self.open_console();
                                }
                            });
                        });

                    ui.add_space(10.0);

                    // Footer Status + VDD Install
                    let status_color = if self.is_error {
                        DANGER
                    } else if running {
                        AMBER
                    } else {
                        MUTED
                    };
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(&self.status_text)
                                .monospace()
                                .size(11.5)
                                .color(status_color),
                        );

                        #[cfg(windows)]
                        ui.with_layout(
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                if self.vdd_installed {
                                    if ui
                                        .add(egui::Button::new(
                                            egui::RichText::new("VDD: OK")
                                                .monospace()
                                                .size(10.0)
                                                .color(MUTED),
                                        ))
                                        .clicked()
                                    {
                                        self.vdd_installed = is_windows_vdd_installed();
                                    }
                                } else {
                                    let vdd_btn = egui::Button::new(
                                        egui::RichText::new("INSTALL VDD")
                                            .monospace()
                                            .size(10.5)
                                            .strong()
                                            .color(AMBER),
                                    )
                                    .stroke(egui::Stroke::new(1.0_f32, AMBER));
                                    if ui.add(vdd_btn).clicked() {
                                        self.install_vdd();
                                    }
                                }
                            },
                        );
                    });
                });
            });
    }
}

fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            _ => {
                use std::fmt::Write as _;
                let _ = write!(out, "%{byte:02X}");
            }
        }
    }
    out
}

fn resolve_server_binary() -> PathBuf {
    let exe_name = if cfg!(windows) {
        "slime-display-server.exe"
    } else {
        "slime-display-server"
    };

    if let Ok(current_exe) = std::env::current_exe() {
        if let Some(dir) = current_exe.parent() {
            let sibling = dir.join(exe_name);
            if sibling.exists() {
                return sibling;
            }
            #[cfg(target_os = "macos")]
            if let Some(bundle_parent) = dir.parent().and_then(|p| p.parent()).and_then(|p| p.parent()) {
                let beside_bundle = bundle_parent.join(exe_name);
                if beside_bundle.exists() {
                    return beside_bundle;
                }
            }
        }
    }

    PathBuf::from(exe_name)
}
