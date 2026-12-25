use super::{FullStackApp, Tool, chrome, metrics};
use crate::ui::theme;
use eframe::egui;
use full_stack::build::is_asm_path;
use full_stack::compilation_pipeline::TargetMode;
use full_stack::runconfig::{
    BuildRef, FsMount, PresentMode, RunConfigDiagnostic, RunConfigField, RunConfigSeverity,
    RunKind, name_conflicts, run_config_from_manifest, validate_config,
};
use full_stack::target_mode::infer_target_mode_for_source;
use full_stack::workspace::VPath;

impl FullStackApp {
    pub(super) fn tool_window(&mut self, ui: &mut egui::Ui) {
        // Flat, not washed: the chrome above and beside it carries the separation now.
        let rect = ui.max_rect();
        ui.painter_at(rect).rect_filled(rect, 0.0, theme::WELL);
        match self.tool {
            Tool::Files => self.explorer_panel(ui),
            Tool::Search => self.search_panel(ui),
            Tool::Run => self.run_panel(ui),
            Tool::Inspect => self.inspect_panel(ui),
        }
    }

    pub(super) fn request_config(&mut self, idx: usize) {
        if idx == self.selected_config || idx >= self.configs().len() {
            return;
        }
        if self.machine_alive() {
            self.pending_config = Some(idx);
        } else {
            self.select_config(idx);
        }
    }

    pub(super) fn confirm_config_switch(&mut self, ctx: &egui::Context) {
        let Some(idx) = self.pending_config else {
            return;
        };
        let Some(config) = self.configs().get(idx) else {
            self.pending_config = None;
            return;
        };
        let response = egui::Modal::new("switch_target".into()).show(ctx, |ui| {
            ui.heading(format!("Switch to {}?", config.name));
            ui.label("Stopping the current machine discards its execution state.");
            ui.horizontal(|ui| {
                if ui.button("Cancel").clicked() {
                    ui.close();
                }
                ui.button("Stop and switch").clicked()
            })
            .inner
        });
        if response.inner {
            self.pending_config = None;
            self.stop_live_machine();
            self.select_config(idx);
        } else if response.should_close() {
            self.pending_config = None;
        }
    }

    fn run_panel(&mut self, ui: &mut egui::Ui) {
        chrome::panel_header(ui, "Run configuration");
        egui::ScrollArea::vertical()
            .id_salt("run_form")
            .show(ui, |ui| self.run_form(ui));
    }

    fn run_form(&mut self, ui: &mut egui::Ui) {
        let now = ui.input(|i| i.time);
        ui.spacing_mut().interact_size.y = FIELD_HEIGHT;
        ui.add_space(metrics::SECTION_GAP);
        // Discover manifests once per frame; both the add combo and the editor read them.
        let manifests = self.discovered_manifests(now);

        chrome::indented(ui, |ui| {
            self.config_selector(ui, ui.available_width());
        });
        ui.add_space(metrics::SECTION_GAP);
        if self.machine_alive() {
            chrome::indented(ui, |ui| {
                ui.label("Stop the machine to edit run configurations.");
            });
            ui.disable();
        }
        self.add_config_control(ui, &manifests);
        if self.selected_config().is_some() {
            ui.add_space(metrics::SECTION_GAP);
            chrome::hairline(ui);
            ui.add_space(metrics::SECTION_GAP);
            self.config_editor(ui, &manifests);
        }
    }

    fn add_config_control(&mut self, ui: &mut egui::Ui, manifests: &[VPath]) {
        let mut added = None;
        chrome::indented(ui, |ui| {
            egui::ComboBox::from_id_salt("add_run_config")
                .icon(chrome::combo_caret)
                .selected_text(theme::ui("Add configuration", theme::TEXT_DIM))
                .width(ui.available_width())
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(false, "From current file")
                        .on_hover_text("Use or create a .build for the active file")
                        .clicked()
                    {
                        self.add_config_for_active_file();
                    }
                    ui.separator();
                    ui.label(theme::label("From a .build file"));
                    for path in manifests {
                        let label =
                            theme::mono(path.as_str(), metrics::STATUS_TEXT_SIZE, theme::TEXT);
                        if ui.selectable_label(false, label).clicked() {
                            added = Some(path.clone());
                        }
                    }
                });
        });
        if let Some(path) = added {
            match run_config_from_manifest(self.workspace.fs(), path) {
                Ok(config) => {
                    self.workspace.run_configs_mut().configs.push(config);
                    let idx = self.configs().len() - 1;
                    self.persist_run_configs();
                    self.select_config(idx);
                }
                Err(err) => {
                    self.status_message = Some(format!("add config failed: {err}"));
                }
            }
        }
    }

    pub(super) fn add_config_for_active_file(&mut self) {
        let Some(path) = self.workspace.active_document().map(|d| d.path().clone()) else {
            self.status_message = Some("open a source file to create a config".to_owned());
            return;
        };
        let file = path.file_name().unwrap_or_default().to_owned();
        let Some(stem) = file
            .strip_suffix(".hll")
            .or_else(|| file.strip_suffix(".s"))
            .map(str::to_owned)
        else {
            self.status_message = Some("configs come from .hll or .s files".to_owned());
            return;
        };
        let manifest_ref = format!("{stem}.build");
        let manifest_path = match path.parent() {
            Some(parent) => parent.join(&manifest_ref),
            None => VPath::parse(&manifest_ref),
        };
        let Ok(manifest_path) = manifest_path else {
            self.status_message = Some(format!("invalid manifest path {manifest_ref}"));
            return;
        };

        if self.workspace.fs().metadata(&manifest_path).is_err() {
            let target = if is_asm_path(&file) {
                TargetMode::Freestanding
            } else {
                let source = self
                    .workspace
                    .document(&path)
                    .map(|doc| doc.text().to_owned())
                    .unwrap_or_default();
                infer_target_mode_for_source(&source, false, TargetMode::Hosted)
            };
            let text = generated_manifest(&file, &stem, target);
            if let Err(err) = self
                .workspace
                .fs_mut()
                .write_file(&manifest_path, text.as_bytes())
            {
                self.status_message = Some(format!("writing {manifest_path} failed: {err}"));
                return;
            }
            if let Err(err) = self.workspace.refresh_tree() {
                self.status_message = Some(format!("refreshing the file tree failed: {err}"));
            }
            self.manifest_cache = None;
        }

        if let Some(idx) = self
            .configs()
            .iter()
            .position(|c| matches!(&c.build, BuildRef::Manifest(p) if p == &manifest_path))
        {
            self.select_config(idx);
            self.status_message = Some(format!("selected the existing config for {file}"));
            return;
        }
        match run_config_from_manifest(self.workspace.fs(), manifest_path) {
            Ok(config) => {
                let name = config.name.clone();
                self.workspace.run_configs_mut().configs.push(config);
                let idx = self.configs().len() - 1;
                self.persist_run_configs();
                self.select_config(idx);
                self.status_message = Some(format!("added run config {name}"));
            }
            Err(err) => self.status_message = Some(format!("add config failed: {err}")),
        }
    }

    fn config_editor(&mut self, ui: &mut egui::Ui, manifests: &[VPath]) {
        let idx = self.selected_config;
        let Some(original) = self.configs().get(idx).cloned() else {
            return;
        };
        let mut config = original.clone();
        // Warn if the name (as last persisted) collides with another config.
        let name_conflict = name_conflicts(&original.name, self.configs(), idx);
        let mut host_buf = std::mem::take(&mut self.mount_host_entry);
        let mut guest_buf = std::mem::take(&mut self.mount_guest_entry);
        let mut remove = false;
        let mut duplicate = false;

        {
            let fs = self.workspace.fs();
            let problems = validate_config(&original, fs);
            chrome::indented(ui, |ui| {
                config_fields(ui, &mut config, manifests, &problems, name_conflict);
                mount_editor(ui, &mut config, &mut host_buf, &mut guest_buf);
                field_problems(ui, &problems, RunConfigField::Mounts);
                breakpoints_editor(ui, &mut config);
                ui.add_space(metrics::SECTION_GAP);
                ui.horizontal(|ui| {
                    if editor_button(ui, "Duplicate") {
                        duplicate = true;
                    }
                    if editor_button(ui, "Remove") {
                        remove = true;
                    }
                });
            });
        }
        self.mount_host_entry = host_buf;
        self.mount_guest_entry = guest_buf;

        if duplicate {
            self.duplicate_config(idx);
            return;
        }
        if remove {
            self.workspace.run_configs_mut().configs.remove(idx);
            self.selected_config = idx.min(self.configs().len().saturating_sub(1));
            self.persist_run_configs();
            self.status_message = Some(format!("removed config {}", original.name));
            return;
        }
        // A kernel/hosted flip must follow into a source-based build target.
        if let BuildRef::SourceWithDefaults { target, .. } = &mut config.build {
            *target = match config.kind {
                RunKind::Hosted => TargetMode::Hosted,
                RunKind::KernelBoot => TargetMode::Kernel,
                RunKind::Freestanding => TargetMode::Freestanding,
            };
        }
        if config != original {
            self.workspace.run_configs_mut().configs[idx] = config;
            self.persist_run_configs();
        }
    }

    fn duplicate_config(&mut self, idx: usize) {
        let Some(mut copy) = self.configs().get(idx).cloned() else {
            return;
        };
        copy.name = format!("{} copy", copy.name);
        copy.name_from_manifest = false;
        self.workspace
            .run_configs_mut()
            .configs
            .insert(idx + 1, copy);
        self.persist_run_configs();
        self.select_config(idx + 1);
    }
}

const FIELD_HEIGHT: f32 = 24.0;

fn field_row(ui: &mut egui::Ui, label: &str, add: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        ui.horizontal(|ui| {
            ui.set_width(82.0);
            ui.label(theme::ui(label, theme::TEXT_DIM));
        });
        add(ui);
    });
}

fn config_fields(
    ui: &mut egui::Ui,
    config: &mut full_stack::runconfig::RunConfig,
    manifests: &[VPath],
    problems: &[RunConfigDiagnostic],
    name_conflict: bool,
) {
    field_row(ui, "Name", |ui| {
        // Typing a name overrides the manifest title, so run.toml starts storing it.
        let response = ui.add(
            egui::TextEdit::singleline(&mut config.name)
                .margin(metrics::FIELD_MARGIN)
                .id_salt("cfg_name")
                .font(egui::TextStyle::Monospace)
                .text_color(theme::TEXT)
                .min_size(egui::vec2(0.0, FIELD_HEIGHT))
                .vertical_align(egui::Align::Center)
                .desired_width(ui.available_width()),
        );
        if response.changed() {
            config.name_from_manifest = false;
        }
    });
    field_problems(ui, problems, RunConfigField::Name);
    if name_conflict {
        let text = "Another configuration has this name.";
        ui.label(theme::ui(text, theme::WARNING));
    }
    field_row(ui, "Kind", |ui| {
        combo(ui, "cfg_kind", kind_tag(config.kind), |ui| {
            for kind in [RunKind::Hosted, RunKind::KernelBoot, RunKind::Freestanding] {
                if combo_item(ui, kind_tag(kind), config.kind == kind) {
                    config.kind = kind;
                }
            }
        });
    });
    field_row(ui, "Build", |ui| {
        combo(ui, "cfg_build", &build_ref_label(config), |ui| {
            for path in manifests {
                let active = matches!(&config.build, BuildRef::Manifest(p) if p == path);
                if combo_item(ui, path.as_str(), active) {
                    config.build = BuildRef::Manifest(path.clone());
                }
            }
        });
    });
    field_problems(ui, problems, RunConfigField::Build);
    field_row(ui, "Display", |ui| {
        combo(ui, "cfg_present", present_tag(config.run.present), |ui| {
            for mode in [
                PresentMode::Terminal,
                PresentMode::Framebuffer,
                PresentMode::Both,
            ] {
                if combo_item(ui, present_tag(mode), config.run.present == mode) {
                    config.run.present = mode;
                }
            }
        });
    });
    field_row(ui, "Autorun", |ui| {
        ui.add(
            egui::TextEdit::singleline(&mut config.run.autorun)
                .margin(metrics::FIELD_MARGIN)
                .id_salt("cfg_autorun")
                .font(egui::TextStyle::Monospace)
                .text_color(theme::TEXT)
                .min_size(egui::vec2(0.0, FIELD_HEIGHT))
                .vertical_align(egui::Align::Center)
                .desired_width(ui.available_width()),
        );
    });
    field_row(ui, "Steps/frame", |ui| {
        ui.add(
            egui::DragValue::new(&mut config.run.max_steps_per_frame)
                .range(1_000..=5_000_000)
                .speed(1_000),
        );
    });
}

fn mount_editor(
    ui: &mut egui::Ui,
    config: &mut full_stack::runconfig::RunConfig,
    host_buf: &mut String,
    guest_buf: &mut String,
) {
    ui.add_space(metrics::SECTION_GAP);
    ui.label(theme::label("mounts"));
    let mut remove_at = None;
    for (i, mount) in config.fs.mounts.iter().enumerate() {
        ui.horizontal(|ui| {
            if remove_glyph(ui, "mount", i) {
                remove_at = Some(i);
            }
            ui.label(theme::mono(
                format!("{} \u{2192} {}", mount.host, mount.guest),
                metrics::STATUS_TEXT_SIZE,
                theme::TEXT_DIM,
            ));
        });
    }
    if let Some(i) = remove_at {
        config.fs.mounts.remove(i);
    }
    ui.horizontal(|ui| {
        mount_field(ui, "mount_host", host_buf, "host path");
        mount_field(ui, "mount_guest", guest_buf, "/guest");
        if editor_button(ui, "Add")
            && !host_buf.trim().is_empty()
            && let Ok(host) = VPath::parse(host_buf.trim())
        {
            config.fs.mounts.push(FsMount {
                host,
                guest: guest_buf.trim().to_owned(),
            });
            host_buf.clear();
            guest_buf.clear();
        }
    });
}

// Persisted breakpoint count only; editing lives in the Debugger dock.
fn breakpoints_editor(ui: &mut egui::Ui, config: &mut full_stack::runconfig::RunConfig) {
    if config.debug.breakpoints.is_empty() {
        return;
    }
    ui.add_space(metrics::SECTION_GAP);
    ui.horizontal(|ui| {
        ui.label(theme::label("breakpoints"));
        ui.label(theme::mono(
            config.debug.breakpoints.len().to_string(),
            metrics::STATUS_TEXT_SIZE,
            theme::TEXT_DIM,
        ));
        if editor_button(ui, "Clear all") {
            config.debug.breakpoints.clear();
        }
    });
}

fn field_problems(ui: &mut egui::Ui, problems: &[RunConfigDiagnostic], field: RunConfigField) {
    for problem in problems.iter().filter(|problem| problem.field == field) {
        let color = match problem.severity {
            RunConfigSeverity::Error => theme::DANGER,
            RunConfigSeverity::Warning => theme::WARNING,
        };
        ui.label(theme::ui(theme::sentence(&problem.message), color));
    }
}

fn mount_field(ui: &mut egui::Ui, id: &str, buf: &mut String, hint: &str) {
    ui.add(
        egui::TextEdit::singleline(buf)
            .margin(metrics::FIELD_MARGIN)
            .id_salt(id)
            .font(egui::TextStyle::Monospace)
            .text_color(theme::TEXT)
            .hint_text(theme::mono(
                hint,
                metrics::STATUS_TEXT_SIZE,
                theme::TEXT_FAINT,
            ))
            .min_size(egui::vec2(0.0, FIELD_HEIGHT))
            .vertical_align(egui::Align::Center)
            .desired_width(92.0),
    );
}

fn remove_glyph(ui: &mut egui::Ui, kind: &str, i: usize) -> bool {
    ui.add(
        egui::Button::new(theme::mono(
            "\u{00D7}",
            metrics::LABEL_TEXT_SIZE,
            theme::TEXT_DIM,
        ))
        .frame(false),
    )
    .on_hover_text(format!("remove {kind} {i}"))
    .clicked()
}

fn editor_button(ui: &mut egui::Ui, label: &str) -> bool {
    chrome::text_button(ui, label, theme::TEXT).clicked()
}

fn combo(ui: &mut egui::Ui, id: &str, current: &str, add: impl FnOnce(&mut egui::Ui)) {
    egui::ComboBox::from_id_salt(id)
        .icon(chrome::combo_caret)
        .width(ui.available_width())
        .truncate()
        .selected_text(theme::ui(current, theme::TEXT))
        .show_ui(ui, add)
        .response
        .on_hover_text(current);
}

fn combo_item(ui: &mut egui::Ui, label: &str, active: bool) -> bool {
    ui.selectable_label(active, theme::ui(label, theme::TEXT))
        .clicked()
}

pub(super) fn kind_tag(kind: RunKind) -> &'static str {
    match kind {
        RunKind::Hosted => "hosted",
        RunKind::KernelBoot => "kernel",
        RunKind::Freestanding => "freestanding",
    }
}

pub(super) fn present_tag(mode: PresentMode) -> &'static str {
    match mode {
        PresentMode::Terminal => "terminal",
        PresentMode::Framebuffer => "framebuffer",
        PresentMode::Both => "both",
    }
}

// The lesson `sum.build` documents every field.
fn generated_manifest(file: &str, stem: &str, target: TargetMode) -> String {
    let target_tag = match target {
        TargetMode::Hosted => "hosted",
        TargetMode::Kernel => "kernel",
        TargetMode::Freestanding => "freestanding",
    };
    let mut text = format!("name = \"{stem}\"\nroot = \"{file}\"\ntarget = \"{target_tag}\"\n");
    if is_asm_path(file) {
        text.push_str("entry = \"_start\"\n");
    }
    text
}

fn build_ref_label(config: &full_stack::runconfig::RunConfig) -> String {
    let path = match &config.build {
        full_stack::runconfig::BuildRef::Manifest(path) => path.as_str(),
        full_stack::runconfig::BuildRef::SourceWithDefaults { root, .. } => root.as_str(),
    };
    path.rsplit('/').next().unwrap_or(path).to_owned()
}
