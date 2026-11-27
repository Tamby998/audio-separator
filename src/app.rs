// Interface : une fenetre, un fichier a deposer, deux pistes en sortie.
use crate::moteur::{self, Demande, Format, Progression};
use crate::taches::Tache;
use std::path::PathBuf;

const EXTENSIONS: &[&str] = &["mp3", "wav", "m4a", "aac", "flac", "ogg", "aiff", "aif", "mp4"];

pub struct App {
    fichier: Option<PathBuf>,
    dossier_sortie: PathBuf,
    paroles: bool,
    soigne: bool,
    tache: Option<Tache>,
    etape: String,
    avancement: f32,
    resultats: Vec<PathBuf>,
    erreur: Option<String>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        cc.egui_ctx.set_visuals(egui::Visuals::dark());
        cc.egui_ctx.set_zoom_factor(1.1);
        Self {
            fichier: None,
            dossier_sortie: dossier_sortie_defaut(),
            paroles: true,
            soigne: false,
            tache: None,
            etape: String::new(),
            avancement: 0.0,
            resultats: Vec::new(),
            erreur: None,
        }
    }

    fn en_cours(&self) -> bool {
        self.tache.is_some()
    }

    fn demarrer(&mut self, ctx: &egui::Context) {
        let Some(entree) = self.fichier.clone() else { return };
        self.resultats.clear();
        self.erreur = None;
        self.avancement = 0.0;
        self.etape = "Preparation".into();
        let contexte = ctx.clone();
        self.tache = Some(Tache::lancer(
            Demande {
                entree,
                dossier_sortie: self.dossier_sortie.clone(),
                paroles: self.paroles,
                format: Format::Mp3,
                soigne: self.soigne,
            },
            move || contexte.request_repaint(),
        ));
    }

    fn recolter(&mut self) {
        let mut fini = false;
        if let Some(tache) = &self.tache {
            while let Ok(message) = tache.recepteur.try_recv() {
                match message {
                    Progression::Etape(texte) => {
                        self.etape = texte;
                        self.avancement = 0.0;
                    }
                    Progression::Avancement(fraction) => self.avancement = fraction,
                    Progression::Termine(fichiers) => {
                        self.resultats = fichiers;
                        self.etape = "Termine".into();
                        fini = true;
                    }
                    Progression::Erreur(message) => {
                        self.erreur = Some(message);
                        self.etape = String::new();
                        fini = true;
                    }
                }
            }
        }
        if fini {
            self.tache = None;
        }
    }

    fn fichiers_deposes(&mut self, ctx: &egui::Context) {
        let deposes = ctx.input(|i| i.raw.dropped_files.clone());
        if let Some(chemin) = deposes.first().map(|f| f.path().to_path_buf()) {
            if !self.en_cours() {
                self.fichier = Some(chemin);
                self.resultats.clear();
                self.erreur = None;
            }
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let ctx = &ctx;
        self.recolter();
        self.fichiers_deposes(ctx);

        egui::Frame::central_panel(ui.style()).show(ui, |ui| {
            ui.add_space(6.0);
            ui.heading("hira-masina");
            ui.label(
                egui::RichText::new("Separe la voix et le playback d'une chanson, et en ecrit les paroles. Tout se passe sur cet ordinateur.")
                    .weak(),
            );
            ui.add_space(14.0);

            // Choix du fichier
            let survol = ctx.input(|i| !i.raw.hovered_files.is_empty());
            let cadre = egui::Frame::group(ui.style()).fill(if survol {
                ui.visuals().selection.bg_fill.gamma_multiply(0.35)
            } else {
                ui.visuals().extreme_bg_color
            });
            cadre.show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.vertical_centered(|ui| {
                    ui.add_space(10.0);
                    match &self.fichier {
                        Some(chemin) => {
                            ui.label(egui::RichText::new(nom_court(chemin)).strong());
                            ui.label(egui::RichText::new(chemin.display().to_string()).weak().small());
                        }
                        None => {
                            ui.label("Glissez une chanson ici");
                            ui.label(egui::RichText::new("mp3, wav, m4a, flac...").weak().small());
                        }
                    }
                    ui.add_space(8.0);
                    if ui
                        .add_enabled(!self.en_cours(), egui::Button::new("Choisir un fichier"))
                        .clicked()
                    {
                        if let Some(chemin) = rfd::FileDialog::new()
                            .add_filter("Audio", EXTENSIONS)
                            .pick_file()
                        {
                            self.fichier = Some(chemin);
                            self.resultats.clear();
                            self.erreur = None;
                        }
                    }
                    ui.add_space(10.0);
                });
            });

            ui.add_space(14.0);

            // Options
            ui.add_enabled_ui(!self.en_cours(), |ui| {
                ui.checkbox(&mut self.paroles, "Ecrire aussi les paroles (paroles.txt et .srt)");
                ui.checkbox(
                    &mut self.soigne,
                    "Qualite soignee : moins d'artefacts, deux fois plus lent",
                );
            });
            ui.label(
                egui::RichText::new(
                    "La premiere transcription telecharge un modele de 574 Mo.",
                )
                .weak()
                .small(),
            );

            ui.add_space(10.0);

            // Action
            ui.horizontal(|ui| {
                let pret = self.fichier.is_some() && !self.en_cours();
                if ui
                    .add_enabled(pret, egui::Button::new("  Separer les pistes  "))
                    .clicked()
                {
                    self.demarrer(ctx);
                }
                if self.en_cours() && ui.button("Arreter").clicked() {
                    if let Some(tache) = &self.tache {
                        tache.interrompre();
                    }
                    self.etape = "Arret en cours".into();
                }
            });

            // Progression
            if self.en_cours() {
                ui.add_space(10.0);
                ui.label(&self.etape);
                ui.add(
                    egui::ProgressBar::new(self.avancement)
                        .show_percentage()
                        .animate(true),
                );
            }

            // Erreur
            if let Some(message) = &self.erreur {
                ui.add_space(14.0);
                egui::Frame::group(ui.style())
                    .fill(ui.visuals().error_fg_color.gamma_multiply(0.12))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(egui::RichText::new("Echec").strong().color(ui.visuals().error_fg_color));
                        ui.label(message);
                    });
            }

            // Resultats
            if !self.resultats.is_empty() {
                ui.add_space(14.0);
                ui.label(egui::RichText::new("Fichiers produits").strong());
                ui.add_space(4.0);
                for chemin in self.resultats.clone() {
                    ui.horizontal(|ui| {
                        ui.label(nom_court(&chemin));
                        if ui.small_button("Ouvrir le dossier").clicked() {
                            if let Some(parent) = chemin.parent() {
                                moteur::reveler(parent);
                            }
                        }
                    });
                }
            }

            // Pied de page
            ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new(format!(
                        "Les pistes sont rangees dans {}",
                        self.dossier_sortie.display()
                    ))
                    .weak()
                    .small(),
                );
            });
        });
    }
}

fn nom_court(chemin: &std::path::Path) -> String {
    chemin
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| chemin.display().to_string())
}

fn dossier_sortie_defaut() -> PathBuf {
    let base = dirs::audio_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("hira-masina")
}
