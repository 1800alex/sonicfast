//! Opt-in capture of the OpenSubsonic Home against the disposable Navidrome
//! fixture: the first Home, a Random mix and a Metal mix playing, Home again
//! with Recently played, a narrow window and Settings › Home mixes.
//!
//! ```sh
//! make -C "$LIBRESONIC_CHECKOUT/integration/navidrome" up
//! cargo build --example subsonic_home
//! LIBRESONIC_TEST_URL=http://127.0.0.1:4535 xvfb-run -a target/debug/examples/subsonic_home
//! ```
//!
//! Captures go to `SONICFAST_REVIEW_OUTPUT`, by default the ignored
//! `.cache/home-review`. Takes no secret command arguments.
use sonicfast::{
    app::{App, AppOptions},
    backend::Waker,
    model::{Action, Page},
    paths::AppDirs,
    settings::Settings,
    subsonic::mixes::Spec,
};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

const SHOTS: [&str; 6] = [
    "home",
    "home-random-mix",
    "home-metal-mix",
    "home-recently-played",
    "home-narrow",
    "settings-mixes",
];

struct Capture {
    app: App,
    output: PathBuf,
    stage: usize,
    pending: bool,
    ready_at: Option<Instant>,
    mix_started: Option<Instant>,
    started: Instant,
}

impl Capture {
    fn ready(&mut self) -> bool {
        let app = &self.app;
        let queued_by = |artists: &[&str]| {
            app.queue.get().is_some_and(|q| {
                q.queue.len() > 50
                    && q.queue.iter().all(|item| match item {
                        sonicfast::api::models::PlayableItem::Track(t) => {
                            t.artists.iter().any(|a| artists.contains(&a.name.as_str()))
                        }
                        _ => false,
                    })
            })
        };
        match SHOTS[self.stage] {
            "home" => {
                app.is_connected()
                    && app.home.new_release_tracks.get().is_some()
                    && app.library.playlists.get().is_some()
            }
            "home-random-mix" => {
                app.queue.get().is_some_and(|q| q.queue.len() > 50) && app.now_playing().is_some()
            }
            // The fixture tags Sonic Echo Heavy Metal and Amber Current
            // Metalcore; "metal" matches both and nothing else.
            "home-metal-mix" => queued_by(&["Sonic Echo", "Amber Current"]),
            // Tracks are 3–7 s long, so a few have counted as played.
            "home-recently-played" => self
                .mix_started
                .is_some_and(|at| at.elapsed() > Duration::from_secs(12)),
            _ => true,
        }
    }

    /// Sets up the stage after the one just captured.
    fn next(&mut self, ctx: &egui::Context) {
        println!("Captured {}", SHOTS[self.stage]);
        match SHOTS[self.stage] {
            "home" => {
                let size = self.app.settings.mixes.clamped_size();
                self.app.actions.push(Action::PlayContext {
                    uri: Spec::random(size).uri(),
                    offset_uri: None,
                    offset_index: None,
                });
                self.app.show_queue_panel = true;
            }
            "home-random-mix" => {
                let size = self.app.settings.mixes.clamped_size();
                let metal = self.app.settings.mixes.genres[0].clone();
                assert_eq!(metal.name, "Metal");
                self.app.actions.push(Action::PlayContext {
                    uri: Spec::genre(&metal, size).uri(),
                    offset_uri: None,
                    offset_index: None,
                });
            }
            "home-metal-mix" => {
                self.mix_started = Some(Instant::now());
                self.app.show_queue_panel = false;
                self.app.actions.push(Action::Open(Page::Home));
            }
            "home-recently-played" => {
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(420.0, 850.0)));
            }
            "home-narrow" => {
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(1200.0, 850.0)));
                ctx.data_mut(|d| {
                    d.insert_temp(egui::Id::new("settings-filter"), "mix".to_string())
                });
                self.app.actions.push(Action::Open(Page::Settings));
            }
            _ => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
        }
        self.stage += 1;
        self.ready_at = None;
    }
}

impl eframe::App for Capture {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        assert!(
            self.started.elapsed() < Duration::from_secs(90),
            "Home capture timed out at {}",
            SHOTS.get(self.stage).unwrap_or(&"the end")
        );
        self.app.background_frame(&ctx);
        self.app.frame_ui(ui);
        if self.stage >= SHOTS.len() {
            return;
        }
        if self.pending {
            let image = ctx.input(|input| {
                input.events.iter().find_map(|event| match event {
                    egui::Event::Screenshot { image, .. } => Some(image.clone()),
                    _ => None,
                })
            });
            if let Some(image) = image {
                let pixels: Vec<_> = image
                    .pixels
                    .iter()
                    .flat_map(|p| p.to_srgba_unmultiplied())
                    .collect();
                image::RgbaImage::from_raw(image.size[0] as u32, image.size[1] as u32, pixels)
                    .unwrap()
                    .save(self.output.join(format!("{}.png", SHOTS[self.stage])))
                    .unwrap();
                self.pending = false;
                self.next(&ctx);
            }
        } else if self.ready() {
            // Let artwork and layout settle before the capture.
            let at = self.ready_at.get_or_insert_with(Instant::now);
            if at.elapsed() > Duration::from_millis(1500) {
                self.pending = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
            }
        }
        ctx.request_repaint_after(Duration::from_millis(20));
    }
}

fn main() -> eframe::Result<()> {
    let output = std::env::var_os("SONICFAST_REVIEW_OUTPUT")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".cache/home-review"));
    std::fs::create_dir_all(&output).unwrap();
    let base = output.join(format!("profile-{}", std::process::id()));
    let dirs = AppDirs {
        config: base.join("config"),
        state: base.join("state"),
        cache: base.join("cache"),
    };
    dirs.ensure().unwrap();
    let settings = Settings {
        audio_device: std::env::var("LIBRESONIC_TEST_DEVICE").ok(),
        ..Default::default()
    };
    let waker = Waker::default();
    let mut app = App::new_subsonic(
        &waker,
        dirs,
        settings,
        AppOptions {
            restore_sign_in: false,
            media_controls: false,
            tray: false,
            autostart: false,
        },
    );
    app.server_form.profile.name = "Navidrome fixture".into();
    app.server_form.profile.url =
        std::env::var("LIBRESONIC_TEST_URL").expect("Set the disposable fixture URL");
    app.server_form.profile.username = "admin".into();
    app.server_form.profile.allow_http = true;
    app.server_form.secret = "admin".into();
    app.actions.push(Action::ServerConnect);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1200.0, 850.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Sonicfast Home capture",
        options,
        Box::new(move |cc| {
            app.attach(&cc.egui_ctx);
            waker.attach(&cc.egui_ctx);
            Ok(Box::new(Capture {
                app,
                output,
                stage: 0,
                pending: false,
                ready_at: None,
                mix_started: None,
                started: Instant::now(),
            }))
        }),
    )
}
