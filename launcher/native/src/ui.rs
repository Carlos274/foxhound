use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::Duration,
};

use anyhow::{Result, bail};
use eframe::egui::{self, Color32, Frame, RichText, Ui, Vec2};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    darner::{Darner, Preload},
    foxhound::{self, Graphics},
    history::{self, Session},
};

const ACCENT: Color32 = Color32::from_rgb(145, 228, 217);
const TEXT: Color32 = Color32::from_rgb(238, 245, 250);
const MUTED: Color32 = Color32::from_rgb(164, 181, 198);
const BACKGROUND: Color32 = Color32::from_rgb(13, 20, 30);
const SURFACE: Color32 = Color32::from_rgb(21, 33, 48);
const LINE: Color32 = Color32::from_rgb(58, 80, 103);
const CONTROL: Color32 = Color32::from_rgb(18, 29, 43);
const SEMIBOLD: &str = "Windows Semibold";

const CUSTOM: &str = "custom";
const ZIP: &str = "darner-zip";
const PRESET: &str = "DARNER_MENU_PRESET";
const CONSOLE: &str = "DARNER_MENU_CONSOLE";
const INTERNAL: &str = "DARNER_MENU_S_RES";
const OUTPUT: &str = "DARNER_MENU_RES";
const DLSS: &str = "DARNER_MENU_DLSS";
const ADAPTER: &str = "DARNER_ADAPTER";
const SIFT: &str = "DARNER_REFRESH_ADD_SIFT";
const SERIES_S: [(&str, &str); 4] = [
    ("720", "quality"),
    ("626", "balanced"),
    ("540", "performance"),
    ("360", "ultraperformance"),
];

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct Saved {
    build: String,
    graphics: Graphics,
}

struct Build {
    id: &'static str,
    title: String,
    darner: Option<PathBuf>,
}

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Home,
    Hardware,
    Diagnostics,
}

enum Event {
    Hardware(Result<Value>),
    History(Vec<Session>),
    Launch(Result<PathBuf>),
}

pub struct MotorPc {
    app: PathBuf,
    local: PathBuf,
    saved: Saved,
    custom: Option<PathBuf>,
    builds: Vec<Build>,
    catalog: Value,
    darner: Option<Darner>,
    fields: BTreeMap<String, String>,
    dirty: BTreeMap<String, String>,
    compiler: Option<Preload>,
    hardware: Option<Result<Value>>,
    sessions: Vec<Session>,
    selected_session: usize,
    reading: bool,
    launching: bool,
    latest_logs: Option<PathBuf>,
    status: String,
    page: Page,
    tx: Sender<Event>,
    rx: Receiver<Event>,
    context: egui::Context,
    artwork: egui::TextureHandle,
    brand: egui::TextureHandle,
}

impl MotorPc {
    pub fn new(ctx: &egui::Context, app: PathBuf, local: PathBuf) -> Result<Self> {
        set_fonts(ctx);
        let mut style = (*ctx.style()).clone();
        style.visuals = egui::Visuals::dark();
        style.visuals.override_text_color = Some(TEXT);
        style.visuals.panel_fill = BACKGROUND;
        style.visuals.window_fill = SURFACE;
        style.visuals.extreme_bg_color = BACKGROUND;
        style.visuals.faint_bg_color = SURFACE;
        style.visuals.selection.bg_fill = LINE;
        style.visuals.widgets.inactive.bg_fill = SURFACE;
        style.visuals.widgets.inactive.weak_bg_fill = CONTROL;
        style.visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1_f32, LINE);
        style.visuals.widgets.hovered.bg_fill = LINE;
        style.visuals.widgets.hovered.weak_bg_fill = LINE;
        style.visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1_f32, ACCENT);
        style.visuals.collapsing_header_frame = true;
        for widget in [
            &mut style.visuals.widgets.inactive,
            &mut style.visuals.widgets.hovered,
            &mut style.visuals.widgets.active,
        ] {
            widget.corner_radius = 6.into();
        }
        style
            .text_styles
            .insert(egui::TextStyle::Body, egui::FontId::proportional(15.));
        style
            .text_styles
            .insert(egui::TextStyle::Button, egui::FontId::new(14., semibold()));
        style
            .text_styles
            .insert(egui::TextStyle::Heading, egui::FontId::new(22., semibold()));
        style.spacing.item_spacing = Vec2::new(10., 8.);
        style.spacing.button_padding = Vec2::new(12., 6.);
        style.spacing.interact_size.y = 36.;
        ctx.set_style(style);
        let road = image::load_from_memory(include_bytes!("../../preview/road.png"))?
            .thumbnail(840, 480)
            .into_rgba8();
        let artwork = ctx.load_texture(
            "road",
            egui::ColorImage::from_rgba_unmultiplied(
                [road.width() as usize, road.height() as usize],
                road.as_raw(),
            ),
            egui::TextureOptions::LINEAR,
        );
        let logo =
            image::load_from_memory(include_bytes!("../../preview/motor-pc.png"))?.into_rgba8();
        let brand = ctx.load_texture(
            "motor-pc-logo",
            egui::ColorImage::from_rgba_unmultiplied(
                [logo.width() as usize, logo.height() as usize],
                logo.as_raw(),
            ),
            egui::TextureOptions::LINEAR,
        );

        let saved = fs::read(config_path(&local))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        let custom = fs::read_to_string(custom_path(&local))
            .ok()
            .map(|path| PathBuf::from(path.trim()))
            .filter(|path| path.is_file());
        let catalog = serde_json::from_slice(&fs::read(
            app.join("interface").join("darner-options.json"),
        )?)?;
        let (tx, rx) = mpsc::channel();
        let mut motor = Self {
            app,
            local,
            saved,
            custom,
            builds: Vec::new(),
            catalog,
            darner: None,
            fields: BTreeMap::new(),
            dirty: BTreeMap::new(),
            compiler: None,
            hardware: None,
            sessions: Vec::new(),
            selected_session: 0,
            reading: false,
            launching: false,
            latest_logs: None,
            status: String::new(),
            page: Page::Home,
            tx,
            rx,
            context: ctx.clone(),
            artwork,
            brand,
        };
        motor.refresh_builds();
        motor.reload_build();
        let app = motor.app.clone();
        motor.worker(move || Event::Hardware(crate::hardware(&app)));
        Ok(motor)
    }

    fn worker(&self, work: impl FnOnce() -> Event + Send + 'static) {
        let tx = self.tx.clone();
        let ctx = self.context.clone();
        thread::spawn(move || {
            let _ = tx.send(work());
            ctx.request_repaint();
        });
    }

    fn refresh_builds(&mut self) {
        self.builds = foxhound::BUILDS
            .iter()
            .filter(|(id, ..)| {
                foxhound::profile_path(&self.app, id).is_ok_and(|path| path.is_file())
            })
            .map(|(id, title, ..)| Build {
                id,
                title: (*title).to_owned(),
                darner: None,
            })
            .collect();
        let zip = Darner::zip_engine(&self.app);
        if zip.is_file() {
            self.builds.push(Build {
                id: ZIP,
                title: "Darner · v2026.12.02.02".into(),
                darner: Some(zip),
            });
        }
        if let Some(path) = &self.custom {
            let darner = Darner::is_darner(path).then(|| path.clone());
            if darner.is_some() || self.builds.iter().any(|build| build.id == "asphalt") {
                self.builds.push(Build {
                    id: CUSTOM,
                    title: format!("Personalizada · {}", file_name(path)),
                    darner,
                });
            }
        }
        if !self.builds.iter().any(|build| build.id == self.saved.build) {
            self.saved.build = self
                .builds
                .iter()
                .find(|build| build.id == CUSTOM)
                .or(self.builds.first())
                .map_or("", |build| build.id)
                .into();
        }
    }

    fn reload_build(&mut self) {
        self.darner = self
            .builds
            .iter()
            .find(|build| build.id == self.saved.build)
            .and_then(|build| build.darner.clone())
            .map(|path| Darner::new(&self.app, &self.local, path, self.saved.build == CUSTOM));
        self.dirty.clear();
        self.fields.clear();
        self.status.clear();
        if let Some(darner) = &self.darner {
            match darner.read() {
                Ok(values) => {
                    for group in self.catalog["groups"]
                        .as_object()
                        .into_iter()
                        .flat_map(|it| it.values())
                    {
                        for (key, item) in group.as_object().into_iter().flatten() {
                            if let Some(value) = values.get(key) {
                                self.fields.insert(key.clone(), value.clone());
                            } else {
                                let first =
                                    item["options"].as_object().and_then(|it| it.keys().next());
                                if let Some(value) = first {
                                    self.fields.insert(key.clone(), value.clone());
                                }
                            }
                        }
                    }
                    if !values.contains_key(SIFT) {
                        self.set_field(SIFT, "1");
                    }
                    self.status = "Os ajustes valem na próxima abertura do Darner.".into();
                }
                Err(err) => self.status = format!("{err:#}"),
            }
        }
    }

    fn set_field(&mut self, key: &str, value: &str) {
        self.fields.insert(key.into(), value.into());
        self.dirty.insert(key.into(), value.into());
    }

    fn field(&self, key: &str) -> &str {
        self.fields.get(key).map(String::as_str).unwrap_or_default()
    }

    fn change_field(&mut self, key: &str, value: &str) {
        self.set_field(key, value);
        let presets = self.catalog["presets"].as_object();
        if let Some(preset) = (key == PRESET)
            .then(|| self.catalog["presets"][value].as_object())
            .flatten()
        {
            for (key, value) in preset.clone() {
                if let Some(value) = value.as_str() {
                    self.set_field(&key, value);
                }
            }
        } else if presets.is_some_and(|it| it.values().any(|preset| preset.get(key).is_some())) {
            self.set_field(PRESET, "custom");
        }
        if self.field(CONSOLE) == "series-s" {
            if key == DLSS {
                let size = SERIES_S
                    .iter()
                    .find(|(_, mode)| *mode == value)
                    .map_or("720", |(size, _)| size);
                self.set_field(INTERNAL, size);
            } else if key == INTERNAL || (key == CONSOLE && self.field(DLSS) == "dlaa") {
                let mode = SERIES_S
                    .iter()
                    .find(|(size, _)| *size == self.field(INTERNAL))
                    .map_or("quality", |(_, mode)| mode);
                self.set_field(DLSS, mode);
            }
        }
        self.status = "Alterações pendentes.".into();
    }

    fn choose_build(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Executável Windows", &["exe"])
            .pick_file()
        else {
            return;
        };
        if !path.is_file()
            || !path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
        {
            self.status = "Escolha um executável .exe existente.".into();
            return;
        }
        let result = write_local(&custom_path(&self.local), path.to_string_lossy().as_bytes());
        if let Err(err) = result {
            self.status = format!("{err:#}");
            return;
        }
        self.custom = Some(path);
        self.saved.build = CUSTOM.into();
        self.refresh_builds();
        self.reload_build();
        if let Err(err) = self.save_config() {
            self.status = format!("{err:#}");
        }
    }

    fn save_config(&self) -> Result<()> {
        write_local(&config_path(&self.local), &serde_json::to_vec(&self.saved)?)
    }

    fn use_darner(&mut self, play: bool, preload: bool) -> Result<()> {
        let Some(darner) = &self.darner else {
            bail!("Selecione uma build do Darner.");
        };
        darner.save(&self.dirty)?;
        self.dirty.clear();
        if preload {
            self.compiler = Some(darner.preload()?);
            self.status = "Lendo shaders e cache…".into();
            self.latest_logs = Some(darner.logs());
        } else if play {
            darner.play()?;
            self.status = "Darner iniciado.".into();
            self.latest_logs = Some(darner.logs());
        } else {
            self.status = "Perfil Darner salvo.".into();
        }
        Ok(())
    }

    fn launch_foxhound(&mut self, paging: bool) -> Result<()> {
        self.save_config()?;
        self.launching = true;
        self.status = if paging {
            "Aguardando o WPR…"
        } else {
            "Abrindo o jogo…"
        }
        .into();
        let app = self.app.clone();
        let local = self.local.clone();
        let build = self.saved.build.clone();
        let custom = self.custom.clone();
        let graphics = self.saved.graphics.clone();
        self.worker(move || {
            Event::Launch(
                foxhound::launch(&app, &local, &build, custom.as_deref(), &graphics, paging)
                    .and_then(|session| {
                        foxhound::wait_started(&session, paging)?;
                        Ok(session)
                    }),
            )
        });
        Ok(())
    }

    fn read_history(&mut self) {
        if self.reading {
            return;
        }
        self.reading = true;
        let darner_home = self.local.join("darner");
        let root = foxhound::capture_root(&self.local);
        self.worker(move || Event::History(history::read(&darner_home, &root)));
    }

    fn tick(&mut self) {
        while let Ok(event) = self.rx.try_recv() {
            match event {
                Event::Hardware(data) => self.hardware = Some(data),
                Event::History(sessions) => {
                    self.sessions = sessions;
                    self.selected_session = self
                        .selected_session
                        .min(self.sessions.len().saturating_sub(1));
                    self.reading = false;
                }
                Event::Launch(result) => {
                    self.launching = false;
                    match result {
                        Ok(session) => {
                            self.latest_logs = Some(session);
                            self.status = "Jogo iniciado.".into();
                        }
                        Err(err) => self.status = format!("{err:#}"),
                    }
                }
            }
        }
        if let Some(compiler) = &mut self.compiler {
            self.context
                .request_repaint_after(Duration::from_millis(170));
            match compiler.update() {
                Ok(None) => {}
                Ok(Some(exit)) => {
                    self.status = if compiler.cancelled {
                        "Pré-carregamento cancelado.".into()
                    } else if exit.success() {
                        match self.darner.as_ref().map(Darner::play) {
                            Some(Ok(())) => "Pré-carregamento concluído. Jogo iniciado.".into(),
                            Some(Err(err)) => format!("{err:#}"),
                            None => "Pré-carregamento concluído.".into(),
                        }
                    } else {
                        format!(
                            "Pré-carregamento encerrou com {exit}. Consulte {}.",
                            file_name(&compiler.log_path)
                        )
                    };
                    self.compiler = None;
                }
                Err(err) => {
                    self.status = format!("{err:#}");
                    self.compiler = None;
                }
            }
        }
    }

    fn navigation(&mut self, ui: &mut Ui, horizontal: bool) {
        let mut menu = |ui: &mut Ui| {
            ui.horizontal(|ui| {
                ui.image((self.brand.id(), Vec2::splat(26.)));
                ui.label(RichText::new("Motor PC").size(18.).family(semibold()));
            });
            if !horizontal {
                ui.add_space(14.);
            }
            for (page, label) in [
                (Page::Home, "Início"),
                (Page::Hardware, "Meu PC"),
                (Page::Diagnostics, "Diagnóstico"),
            ] {
                let response = if horizontal {
                    ui.selectable_label(page == self.page, label)
                } else {
                    ui.add_sized(
                        [ui.available_width(), 35.],
                        egui::Button::selectable(page == self.page, label),
                    )
                };
                if response.clicked() {
                    self.page = page;
                    if page == Page::Diagnostics {
                        self.read_history();
                    }
                }
            }
        };
        if horizontal {
            ui.horizontal_wrapped(menu);
        } else {
            menu(ui);
        }
    }

    fn home(&mut self, ui: &mut Ui) {
        panel(ui, |ui| {
            let title = self
                .builds
                .iter()
                .find(|build| build.id == self.saved.build)
                .map_or("Nenhuma build disponível", |build| build.title.as_str());
            let heading = title.strip_prefix("Personalizada · ").unwrap_or(title);
            ui.label(RichText::new(heading).size(30.).family(semibold()));
            ui.label(RichText::new("Build do jogo").color(MUTED));
            let mut build = self.saved.build.clone();
            let mut choose = false;
            ui.add_enabled_ui(self.compiler.is_none() && !self.launching, |ui| {
                ui.horizontal_wrapped(|ui| {
                    egui::ComboBox::from_id_salt("build")
                        .selected_text(title)
                        .width(ui.available_width().min(335.) - 8.)
                        .show_ui(ui, |ui| {
                            for option in &self.builds {
                                ui.selectable_value(&mut build, option.id.into(), &option.title);
                            }
                        });
                    choose = ui.button("Escolher .exe").clicked();
                });
            });
            if choose {
                self.choose_build();
            } else if build != self.saved.build
                && self.builds.iter().any(|option| option.id == build)
            {
                self.saved.build = build;
                self.reload_build();
                if let Err(err) = self.save_config() {
                    self.status = format!("{err:#}");
                }
            }
            if self.saved.build == CUSTOM && self.darner.is_none() {
                ui.label(
                    RichText::new(
                        "Os ajustes abaixo exigem um executável compatível com o Foxhound.",
                    )
                    .color(MUTED),
                );
            }
            if ui.available_width() > 610. {
                let (rect, _) = ui.allocate_exact_size(
                    Vec2::new(ui.available_width(), 148.),
                    egui::Sense::hover(),
                );
                let art = self.artwork.size_vec2();
                let half_height = (art.x / art.y * rect.height() / rect.width() / 2.).min(0.40);
                ui.painter().image(
                    self.artwork.id(),
                    rect,
                    egui::Rect::from_min_max(
                        egui::pos2(0., 0.62 - half_height),
                        egui::pos2(1., 0.62 + half_height),
                    ),
                    Color32::WHITE,
                );
            }
        });
        ui.add_space(8.);
        panel(ui, |ui| {
            if self.darner.is_some() {
                self.darner_settings(ui);
            } else {
                self.foxhound_settings(ui);
            }
        });
    }

    fn darner_settings(&mut self, ui: &mut Ui) {
        ui.heading("Configurações do Darner");
        let mut action = None;
        ui.add_enabled_ui(self.compiler.is_none() && !self.fields.is_empty(), |ui| {
            ui.horizontal_wrapped(|ui| {
                if primary(ui, "Jogar").clicked() {
                    action = Some((true, false));
                }
                if ui.button("Pré-carregar shaders e jogar").clicked() {
                    action = Some((true, true));
                }
                if ui.button("Salvar perfil").clicked() {
                    action = Some((false, false));
                }
            });
        });
        if let Some((play, preload)) = action {
            if let Err(err) = self.use_darner(play, preload) {
                self.status = format!("{err:#}");
            }
        }
        ui.label(RichText::new(&self.status).color(MUTED));
        if let Some(compiler) = &mut self.compiler {
            if let Some(progress) = &compiler.progress {
                ui.label(progress.message);
                if progress.total > 0 {
                    ui.add(
                        egui::ProgressBar::new(
                            (progress.done as f32 / progress.total as f32).clamp(0., 1.),
                        )
                        .fill(ACCENT)
                        .text(format!("{} de {}", progress.done, progress.total)),
                    );
                }
            }
            if ui
                .add_enabled(
                    !compiler.cancelled,
                    egui::Button::new("Cancelar compilação"),
                )
                .clicked()
            {
                if let Err(err) = compiler.cancel() {
                    self.status = format!("{err:#}");
                }
            }
        }

        let mut change = None;
        let adapters = self
            .hardware
            .as_ref()
            .and_then(|it| it.as_ref().ok())
            .and_then(|it| it["adapters"].as_array());
        ui.add_enabled_ui(self.compiler.is_none(), |ui| {
            if let Some(groups) = self.catalog["groups"].as_object() {
                for (heading, fields) in groups {
                    darner_group(heading, &self.saved.build).show(ui, |ui| {
                            for (key, field) in fields.as_object().into_iter().flatten() {
                                let series_x = self.field(CONSOLE) == "series-x";
                                if (key == INTERNAL && series_x) || (key == OUTPUT && !series_x) { continue; }
                                let old = self.field(key);
                                let mut value = old.to_owned();
                                let options = field["options"].as_object();
                                let label = if key == ADAPTER && old.is_empty() { "Automática" } else {
                                    options.and_then(|it| it.get(old)).and_then(Value::as_str)
                                        .unwrap_or(if old.is_empty() { "Padrão" } else { old })
                                };
                                ui.columns(2, |columns| {
                                    columns[0].label(field["label"].as_str().unwrap_or(key));
                                    let width = columns[1].available_width().min(255.) - 12.;
                                    egui::ComboBox::from_id_salt(key).width(width).selected_text(label)
                                        .show_ui(&mut columns[1], |ui| {
                                            if key == ADAPTER {
                                                ui.selectable_value(&mut value, String::new(), "Automática");
                                                for adapter in adapters.into_iter().flatten().filter_map(|it| it["name"].as_str()) {
                                                    ui.selectable_value(&mut value, adapter.into(), adapter);
                                                }
                                            } else {
                                                for (candidate, label) in options.into_iter().flatten() {
                                                    if key == DLSS && candidate == "dlaa" && !series_x { continue; }
                                                    ui.selectable_value(&mut value, candidate.clone(), label.as_str().unwrap_or(candidate));
                                                }
                                            }
                                        });
                                });
                                if value != old { change = Some((key.clone(), value)); }
                            }
                        });
                }
            }
            egui::CollapsingHeader::new("Ferramentas no jogo").show(ui, |ui| {
                ui.label("Pressione F1 para editar teclas, gerenciar cache e shaders ou importar e exportar saves.");
            });
        });
        if let Some((key, value)) = change {
            self.change_field(&key, &value);
        }
    }

    fn foxhound_settings(&mut self, ui: &mut Ui) {
        let mut action = None;
        ui.heading("Configurações gráficas");
        ui.add_enabled_ui(!self.launching, |ui| {
            let graphics = &mut self.saved.graphics;
            for (label, value, options) in [
                (
                    "Escalonamento DLSS",
                    &mut graphics.dlss,
                    &[
                        ("Performance", "Performance"),
                        ("Balanced", "Balanced"),
                        ("Quality", "Quality"),
                        ("Desligado", "Desligado"),
                    ][..],
                ),
                (
                    "Geração de quadros",
                    &mut graphics.framegen,
                    &[("2", "FSR 3 · 2×"), ("0", "Desligada")][..],
                ),
                (
                    "Texturas",
                    &mut graphics.textures,
                    &[("Auto", "Auto"), ("Sob demanda", "Sob demanda")][..],
                ),
            ] {
                ui.horizontal(|ui| {
                    ui.label(label);
                    let selected = options
                        .iter()
                        .find(|(key, _)| *key == value)
                        .map_or(value.as_str(), |(_, label)| label);
                    egui::ComboBox::from_id_salt(label)
                        .selected_text(selected)
                        .show_ui(ui, |ui| {
                            for (key, label) in options {
                                ui.selectable_value(value, (*key).into(), *label);
                            }
                        });
                });
            }
            ui.checkbox(&mut graphics.pool, "Pool Pack");
            ui.separator();
            ui.heading("Memória e detalhe");
            ui.add(
                egui::Slider::new(&mut graphics.vram, 4.0..=8.0)
                    .step_by(0.5)
                    .text("Teto de VRAM (GB)"),
            );
            ui.add(
                egui::Slider::new(&mut graphics.lod, 0.3..=1.0)
                    .step_by(0.05)
                    .text("Distância de detalhe"),
            );
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(
                        !self.saved.build.is_empty(),
                        egui::Button::new(RichText::new("Jogar").color(BACKGROUND).strong())
                            .fill(ACCENT),
                    )
                    .clicked()
                {
                    action = Some(true);
                }
                if ui.button("Salvar perfil").clicked() {
                    action = Some(false);
                }
                if ui.button("Restaurar padrão").clicked() {
                    self.saved.graphics = Graphics::default();
                    self.status = "Valores de referência restaurados. Salve para guardar.".into();
                }
            });
        });
        if let Some(play) = action {
            let result = if play {
                self.launch_foxhound(false)
            } else {
                self.save_config()
            };
            if let Err(err) = result {
                self.status = format!("{err:#}");
            } else if !play {
                self.status = "Perfil salvo.".into();
            }
        }
        ui.label(RichText::new(&self.status).color(MUTED));
    }

    fn hardware_view(&self, ui: &mut Ui) {
        ui.heading("Meu PC");
        let data = match &self.hardware {
            Some(Ok(data)) => data,
            Some(Err(error)) => {
                ui.label(format!("{error:#}"));
                return;
            }
            None => {
                ui.label("Detectando hardware…");
                return;
            }
        };
        panel(ui, |ui| {
            ui.heading("Sistema");
            ui.label(format!(
                "Processador · {}",
                data["processor"]
                    .as_str()
                    .filter(|it| !it.is_empty())
                    .unwrap_or("Indisponível")
            ));
            ui.label(format!(
                "Núcleos / threads · {} / {}",
                data["cores"].as_u64().unwrap_or(0),
                data["threads"].as_u64().unwrap_or(0)
            ));
            ui.label(format!("RAM instalada · {}", gib(&data["ramBytes"])));
            ui.label(format!(
                "Windows · {} {}",
                data["windows"].as_str().unwrap_or("Indisponível"),
                data["build"].as_str().unwrap_or("")
            ));
        });
        ui.add_space(8.);
        panel(ui, |ui| {
            ui.heading("Placas de vídeo");
            for gpu in data["adapters"].as_array().into_iter().flatten() {
                ui.label(format!(
                    "{} · {} de VRAM",
                    gpu["name"].as_str().unwrap_or("Indisponível"),
                    gib(&gpu["vramBytes"])
                ));
            }
        });
    }

    fn diagnostics(&mut self, ui: &mut Ui) {
        ui.heading("Diagnóstico");
        panel(ui, |ui| {
            ui.heading("Paginação");
            ui.label(
                RichText::new(
                    "O WPR pede autorização do Windows. O ETL fica junto ao mapa de buffers.",
                )
                .color(MUTED),
            );
            ui.horizontal_wrapped(|ui| {
                let available = !self.launching
                    && self.compiler.is_none()
                    && foxhound::diagnostic_available(&self.app);
                if ui
                    .add_enabled(available, egui::Button::new("Jogar com diagnóstico"))
                    .clicked()
                {
                    if let Err(err) = self.launch_foxhound(true) {
                        self.status = format!("{err:#}");
                    }
                }
                if ui.button("Abrir pasta de logs").clicked() {
                    let path = self
                        .latest_logs
                        .clone()
                        .unwrap_or_else(|| foxhound::capture_root(&self.local));
                    if let Err(err) = crate::open_logs(&path) {
                        self.status = format!("{err:#}");
                    }
                }
            });
            if !self.status.is_empty() {
                ui.label(RichText::new(&self.status).color(MUTED));
            }
        });
        ui.add_space(8.);
        panel(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.heading("Desempenho por partida");
                if ui
                    .add_enabled(!self.reading, egui::Button::new("Atualizar"))
                    .clicked()
                {
                    self.read_history();
                }
            });
            if self.reading {
                ui.label("Lendo logs das partidas…");
            }
            if self.sessions.is_empty() {
                if !self.reading {
                    ui.label("Ainda não há partidas com dados de jogo nos logs.");
                }
                return;
            }
            ui.label(
                RichText::new(
                    "FPS mediano antes do frame gen. Cenas diferentes podem ter cargas diferentes.",
                )
                .color(MUTED),
            );
            let eligible = || {
                self.sessions
                    .iter()
                    .enumerate()
                    .filter(|(_, item)| item.executable.is_some() && item.samples >= 20)
            };
            let fps = eligible().min_by(|(_, a), (_, b)| {
                b.fps
                    .total_cmp(&a.fps)
                    .then_with(|| a.p95.total_cmp(&b.p95))
            });
            let stable = eligible().min_by(|(_, a), (_, b)| {
                a.p95
                    .total_cmp(&b.p95)
                    .then_with(|| slow_rate(a).total_cmp(&slow_rate(b)))
                    .then_with(|| b.fps.total_cmp(&a.fps))
            });
            let mut selection = self.selected_session;
            if let (Some((fps_index, fastest)), Some((stable_index, smoothest))) = (fps, stable) {
                ui.separator();
                ui.heading("Destaques dos logs");
                for (label, index, run, value) in [
                    (
                        "Mais FPS",
                        fps_index,
                        fastest,
                        format!("{} FPS", number(fastest.fps)),
                    ),
                    (
                        "Mais estável",
                        stable_index,
                        smoothest,
                        format!("{} ms no p95", number(smoothest.p95)),
                    ),
                ] {
                    if ui
                        .selectable_label(
                            index == selection,
                            format!(
                                "{label} · {} · {value} · {}",
                                run.executable.as_deref().unwrap_or(&run.name),
                                run.name
                            ),
                        )
                        .clicked()
                    {
                        selection = index;
                    }
                }
            }
            ui.separator();
            let ceiling = self
                .sessions
                .iter()
                .take(8)
                .map(|run| run.fps)
                .fold(30., f64::max);
            for (index, run) in self.sessions.iter().take(8).enumerate() {
                let mut row = |ui: &mut Ui| {
                    if ui
                        .selectable_label(
                            index == selection,
                            format!("{} · {} · {} FPS", run.started, run.name, number(run.fps)),
                        )
                        .clicked()
                    {
                        selection = index;
                    }
                    let width = (ui.available_width() - 6.).clamp(0., 350.);
                    ui.add(
                        egui::ProgressBar::new((run.fps / ceiling) as f32)
                            .desired_width(width)
                            .fill(if index == selection { ACCENT } else { LINE }),
                    );
                };
                if ui.available_width() >= 740. {
                    ui.horizontal(row);
                } else {
                    ui.vertical(|ui| row(ui));
                }
            }
            ui.separator();
            let selected = &self.sessions[selection];
            egui::ComboBox::from_id_salt("sessions")
                .selected_text(format!("{} · {}", selected.started, selected.name))
                .width(ui.available_width().min(420.) - 8.)
                .show_ui(ui, |ui| {
                    for (index, run) in self.sessions.iter().enumerate() {
                        ui.selectable_value(
                            &mut selection,
                            index,
                            format!("{} · {}", run.started, run.name),
                        );
                    }
                });
            self.selected_session = selection;
            session_details(ui, &self.sessions[selection]);
        });
    }
}

impl eframe::App for MotorPc {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.tick();
        if ctx.screen_rect().width() >= 850. {
            egui::SidePanel::left("navigation")
                .exact_width(148.)
                .resizable(false)
                .frame(Frame::new().fill(SURFACE).inner_margin(14))
                .show(ctx, |ui| self.navigation(ui, false));
        } else {
            egui::TopBottomPanel::top("navigation")
                .frame(Frame::new().fill(SURFACE).inner_margin(10))
                .show(ctx, |ui| self.navigation(ui, true));
        }
        egui::CentralPanel::default()
            .frame(Frame::new().fill(BACKGROUND).inner_margin(16))
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt(self.page as u8)
                    .show(ui, |ui| match self.page {
                        Page::Home => self.home(ui),
                        Page::Hardware => self.hardware_view(ui),
                        Page::Diagnostics => self.diagnostics(ui),
                    });
            });
    }
}

fn panel(ui: &mut Ui, content: impl FnOnce(&mut Ui)) {
    Frame::new()
        .fill(SURFACE)
        .stroke(egui::Stroke::new(1_f32, LINE))
        .corner_radius(11)
        .inner_margin(18)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            content(ui);
        });
}

fn darner_group(heading: &str, build: &str) -> egui::CollapsingHeader {
    egui::CollapsingHeader::new(RichText::new(heading).family(semibold()).size(15.))
        .id_salt((build, heading))
        .default_open(heading == "Imagem")
}

fn semibold() -> egui::FontFamily {
    egui::FontFamily::Name(SEMIBOLD.into())
}

fn set_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let paths = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| "C:\\Windows".into())
        .join("Fonts");
    if let Ok(data) = fs::read(paths.join("segoeui.ttf")) {
        fonts
            .font_data
            .insert("Windows UI".into(), egui::FontData::from_owned(data).into());
        fonts
            .families
            .entry(egui::FontFamily::Proportional)
            .or_default()
            .insert(0, "Windows UI".into());
    }
    let mut headings = fonts.families[&egui::FontFamily::Proportional].clone();
    if let Ok(data) = fs::read(paths.join("seguisb.ttf")) {
        fonts
            .font_data
            .insert(SEMIBOLD.into(), egui::FontData::from_owned(data).into());
        headings.insert(0, SEMIBOLD.into());
    }
    fonts.families.insert(semibold(), headings);
    ctx.set_fonts(fonts);
}

fn primary(ui: &mut Ui, label: &str) -> egui::Response {
    ui.add(egui::Button::new(RichText::new(label).color(BACKGROUND).strong()).fill(ACCENT))
}

fn session_details(ui: &mut Ui, run: &Session) {
    ui.label(format!(
        "Executável · {}",
        run.executable
            .as_deref()
            .unwrap_or("Sem identificação no log")
    ));
    ui.label(format!(
        "FPS no décimo mais lento · {}",
        number(run.low_fps)
    ));
    ui.label(format!(
        "Tempo de quadro · p95 {} ms · maior amostra {} ms",
        number(run.p95),
        number(run.max_ms)
    ));
    ui.label(format!(
        "Amostras acima de 50 ms · {} de {}",
        run.slow, run.samples
    ));
    ui.label(format!(
        "Pico de RAM compartilhada · {}",
        run.shared
            .map_or("Sem leitura".into(), |mb| format!("{} MB", number(mb)))
    ));
    ui.heading("O que apareceu nas quedas");
    if run.compiling > 0 {
        ui.label(format!(
            "Compilação ou espera por pipeline em {} amostras lentas.",
            run.compiling
        ));
    }
    if run.texture > 0 {
        ui.label(format!(
            "Fila de texturas sem espaço em {} amostras lentas.",
            run.texture
        ));
    }
    if let (Some(prep), Some(copies), Some(back)) = (run.prep, run.copies, run.readback) {
        ui.label(format!("Medianas nas amostras lentas · preparação {} ms · cópias {} ms · leitura da GPU {} ms.", number(prep), number(copies), number(back)));
    } else {
        ui.label("O log não registrou médias acima de 50 ms.");
    }
    if !run.finished {
        ui.label("O encerramento da partida ainda não consta no log.");
    }
}

fn slow_rate(run: &Session) -> f64 {
    run.slow as f64 / run.samples as f64
}
fn number(value: f64) -> String {
    format!("{value:.1}")
        .trim_end_matches(".0")
        .replace('.', ",")
}

fn gib(value: &Value) -> String {
    value
        .as_u64()
        .filter(|bytes| *bytes > 0)
        .map_or("Indisponível".into(), |bytes| {
            format!("{} GB", number(bytes as f64 / 1_073_741_824.))
        })
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}
fn config_path(local: &Path) -> PathBuf {
    local.join("MotorPC").join("perfil-rust.json")
}
fn custom_path(local: &Path) -> PathBuf {
    local.join("MotorPC").join("build-personalizada.txt")
}

fn write_local(path: &Path, bytes: &[u8]) -> Result<()> {
    fs::create_dir_all(path.parent().expect("path inside MotorPC profile"))?;
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    fs::write(&tmp, bytes)?;
    fs::rename(tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_build_and_graphics_from_profiles_with_old_audio_fields() {
        let old: Saved = serde_json::from_str(
            r#"{"build":"custom","graphics":{"vram":8.0},"music":"trailer.mp3","music_disabled":false}"#,
        ).unwrap();
        assert_eq!(old.build, "custom");
        assert_eq!(old.graphics.vram, 8.);
        assert!(serde_json::to_value(&old).unwrap().get("music").is_none());
    }

    #[test]
    fn darner_group_click_only_toggles_the_selected_group() {
        let ctx = egui::Context::default();
        set_fonts(&ctx);
        ctx.style_mut(|style| style.animation_time = 0.);
        let center = egui::pos2(200., 100.);
        let run = |events| {
            let mut result = [(center, false); 2];
            let _ = ctx.run(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        for (index, name) in ["Imagem", "Memória"].into_iter().enumerate() {
                            let group = darner_group(name, CUSTOM).show(ui, |ui| {
                                ui.label("Opções");
                            });
                            result[index] =
                                (group.header_response.rect.center(), group.fully_open());
                        }
                    });
                },
            );
            result
        };
        let click = |point| {
            let event = |pressed| egui::Event::PointerButton {
                pos: point,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            run(vec![
                egui::Event::PointerMoved(point),
                event(true),
                event(false),
            ])
        };

        let first = run(vec![]);
        assert!(first[0].1);
        assert!(!first[1].1);
        let collapsed = click(first[0].0);
        assert!(!collapsed[0].1);
        assert!(!collapsed[1].1);
        let memory_open = click(collapsed[1].0);
        assert!(!memory_open[0].1);
        assert!(memory_open[1].1);
    }
}
