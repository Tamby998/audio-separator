// Interface : une fenetre, un fichier a deposer, deux pistes en sortie.
use crate::editeur::Editeur;
use crate::instruments::Detection;
use crate::moteur::paroles::Langue;
use crate::lecture::Lecteur;
use crate::moteur::{self, Demande, Format, Progression};
use crate::taches::Tache;
use std::path::PathBuf;

pub const EXTENSIONS: &[&str] = &["mp3", "wav", "m4a", "aac", "flac", "ogg", "aiff", "aif", "mp4"];

/// Les deux moities de l'application : d'abord separer, ensuite arranger.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Separer,
    Arranger,
}

pub struct App {
    page: Page,
    editeur: Option<Editeur>,
    /// Ecoute rapide d'une piste produite : un seul lecteur a la fois.
    ecoute: Option<(PathBuf, Lecteur)>,
    /// Reconnaissance d'instruments, calculee dans un fil.
    #[allow(clippy::type_complexity)]
    attente_instruments: Option<std::sync::mpsc::Receiver<anyhow::Result<(PathBuf, Detection)>>>,
    detection: Option<(PathBuf, Detection)>,
    fichier: Option<PathBuf>,
    dossier_sortie: PathBuf,
    paroles: bool,
    langue: Langue,
    soigne: bool,
    tache: Option<Tache>,
    etape: String,
    avancement: f32,
    resultats: Vec<PathBuf>,
    /// Message neutre, par opposition a `erreur` qui s'affiche en rouge.
    avis: Option<String>,
    erreur: Option<String>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        cc.egui_ctx.set_visuals(egui::Visuals::dark());
        cc.egui_ctx.set_zoom_factor(1.1);
        Self {
            page: Page::Separer,
            editeur: None,
            ecoute: None,
            attente_instruments: None,
            detection: None,
            fichier: None,
            dossier_sortie: dossier_sortie_defaut(),
            paroles: true,
            langue: Langue::Auto,
            soigne: false,
            tache: None,
            etape: String::new(),
            avancement: 0.0,
            resultats: Vec::new(),
            avis: None,
            erreur: None,
        }
    }

    fn en_cours(&self) -> bool {
        self.tache.is_some()
    }

    fn demarrer(&mut self, ctx: &egui::Context) {
        let Some(entree) = self.fichier.clone() else { return };
        self.arreter_ecoute();
        self.resultats.clear();
        self.erreur = None;
        self.avis = None;
        self.avancement = 0.0;
        self.etape = "Preparation".into();
        let contexte = ctx.clone();
        self.tache = Some(Tache::lancer(
            Demande {
                entree,
                dossier_sortie: self.dossier_sortie.clone(),
                paroles: self.paroles,
                langue: self.langue,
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
                        self.avis = None;
                        fini = true;
                    }
                    Progression::Arrete => {
                        self.etape = String::new();
                        self.avancement = 0.0;
                        self.avis = Some("Arrete. Aucun fichier ecrit.".into());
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

    fn analyser_instruments(&mut self, chemin: &std::path::Path, ctx: &egui::Context) {
        let (envoi, reception) = std::sync::mpsc::channel();
        let fichier = chemin.to_path_buf();
        let contexte = ctx.clone();
        self.detection = None;
        self.erreur = None;
        let lance = std::thread::Builder::new()
            .name("instruments".into())
            .spawn(move || {
                let resultat = crate::audio::lire(&fichier).and_then(|piste| {
                    crate::instruments::analyser(&piste, &|_| {}, &|_| {}, &|| false)
                });
                let _ = envoi.send(resultat.map(|detection| (fichier, detection)));
                contexte.request_repaint();
            });
        if lance.is_ok() {
            self.attente_instruments = Some(reception);
        } else {
            self.erreur = Some("impossible de lancer la reconnaissance".into());
        }
    }

    fn recolter_instruments(&mut self) {
        let Some(reception) = &self.attente_instruments else { return };
        match reception.try_recv() {
            Ok(Ok(resultat)) => {
                self.attente_instruments = None;
                self.detection = Some(resultat);
            }
            Ok(Err(e)) => {
                self.attente_instruments = None;
                self.erreur = Some(format!("{e:#}"));
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.attente_instruments = None;
                self.erreur = Some("la reconnaissance s'est interrompue".into());
            }
        }
    }

    fn panneau_instruments(&mut self, ui: &mut egui::Ui) {
        let Some((chemin, detection)) = &self.detection else { return };
        crate::instruments::panneau(
            ui,
            &format!("Instruments de {}", nom_court(chemin)),
            detection,
        );
    }

    fn arreter_ecoute(&mut self) {
        if let Some((_, lecteur)) = &self.ecoute {
            lecteur.arreter();
        }
        self.ecoute = None;
    }

    /// Charge la piste et la joue depuis le debut. Le decodage d'un MP3 de
    /// quatre minutes prend moins d'une seconde : on le fait sur place.
    fn ecouter(&mut self, chemin: &std::path::Path) {
        self.arreter_ecoute();
        match crate::audio::lire(chemin).and_then(|piste| Lecteur::ouvrir(&piste)) {
            Ok(lecteur) => {
                lecteur.jouer_depuis(0.0);
                self.ecoute = Some((chemin.to_path_buf(), lecteur));
                self.erreur = None;
            }
            Err(e) => self.erreur = Some(format!("ecoute impossible : {e:#}")),
        }
    }

    fn ouvrir_editeur(&mut self, chemin: &std::path::Path) {
        match Editeur::ouvrir(chemin) {
            Ok(editeur) => {
                self.editeur = Some(editeur);
                self.page = Page::Arranger;
                self.erreur = None;
            }
            Err(e) => {
                self.erreur = Some(format!("{e:#}"));
                self.page = Page::Arranger;
            }
        }
    }

    fn page_arranger(&mut self, ui: &mut egui::Ui) {
        if let Some(editeur) = &mut self.editeur {
            editeur.afficher(ui);
            return;
        }

        egui::Frame::group(ui.style())
            .fill(ui.visuals().extreme_bg_color)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.vertical_centered(|ui| {
                    ui.add_space(16.0);
                    ui.label("Choisissez un playback a retoucher");
                    ui.label(
                        egui::RichText::new("celui que la separation vient de produire, ou n'importe quel fichier audio")
                            .weak()
                            .small(),
                    );
                    ui.add_space(10.0);
                    if ui.button("Choisir un fichier").clicked() {
                        if let Some(chemin) = rfd::FileDialog::new()
                            .add_filter("Audio", EXTENSIONS)
                            .pick_file()
                        {
                            self.ouvrir_editeur(&chemin);
                        }
                    }
                    ui.add_space(16.0);
                });
            });

        if let Some(message) = &self.erreur {
            ui.add_space(14.0);
            egui::Frame::group(ui.style())
                .fill(ui.visuals().error_fg_color.gamma_multiply(0.12))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        egui::RichText::new("Echec")
                            .strong()
                            .color(ui.visuals().error_fg_color),
                    );
                    ui.label(message);
                });
        }
    }

    fn fichiers_deposes(&mut self, ctx: &egui::Context) {
        let deposes = ctx.input(|i| i.raw.dropped_files.clone());
        if let Some(chemin) = deposes.first().map(|f| f.path().to_path_buf()) {
            if self.page == Page::Arranger {
                self.ouvrir_editeur(&chemin);
            } else if !self.en_cours() {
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
        self.recolter_instruments();
        self.fichiers_deposes(ctx);

        egui::Frame::central_panel(ui.style()).show(ui, |ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.heading("hira-masina");
                ui.add_space(12.0);
                ui.selectable_value(&mut self.page, Page::Separer, "Separer");
                ui.selectable_value(&mut self.page, Page::Arranger, "Arranger");
            });
            ui.label(
                egui::RichText::new(match self.page {
                    Page::Separer => "Separe la voix et le playback d'une chanson, et en ecrit les paroles.",
                    Page::Arranger => "Repete le refrain, change la tonalite, colle deux chants.",
                })
                .weak(),
            );
            ui.add_space(14.0);

            if self.page == Page::Arranger {
                self.page_arranger(ui);
                return;
            }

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
                if self.paroles {
                    ui.horizontal(|ui| {
                        ui.add_space(20.0);
                        ui.label("Langue du chant :");
                        for choix in Langue::TOUTES {
                            ui.selectable_value(&mut self.langue, choix, choix.nom());
                        }
                    });
                }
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

            // Avis neutre (un arret demande, par exemple)
            if let Some(message) = &self.avis {
                ui.add_space(14.0);
                ui.label(egui::RichText::new(message).weak());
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
                        let audio = chemin
                            .extension()
                            .and_then(|e| e.to_str())
                            .is_some_and(|e| EXTENSIONS.contains(&e));
                        ui.label(nom_court(&chemin));

                        if audio {
                            let joue = self
                                .ecoute
                                .as_ref()
                                .is_some_and(|(c, l)| *c == chemin && l.en_lecture());
                            if ui
                                .small_button(if joue { "Arreter" } else { "Ecouter" })
                                .clicked()
                            {
                                if joue {
                                    self.arreter_ecoute();
                                } else {
                                    self.ecouter(&chemin);
                                }
                            }
                            if joue {
                                if let Some((_, lecteur)) = &self.ecoute {
                                    ui.label(
                                        egui::RichText::new(duree_lisible(
                                            lecteur.position_secondes(),
                                        ))
                                        .weak()
                                        .small(),
                                    );
                                }
                                ui.ctx().request_repaint();
                            }
                        }

                        if ui.small_button("Ouvrir le dossier").clicked() {
                            if let Some(parent) = chemin.parent() {
                                moteur::reveler(parent);
                            }
                        }
                        // Passerelle entre les deux moities : on enchaine sur
                        // l'arrangement sans rechercher le fichier a la main.
                        if audio
                            && ui
                                .add_enabled(
                                    self.attente_instruments.is_none(),
                                    egui::Button::new("Quel instrument ?").small(),
                                )
                                .on_hover_text("Reconnait les instruments et propose d'autres versions")
                                .clicked()
                        {
                            self.analyser_instruments(&chemin, ctx);
                        }
                        if audio && ui.small_button("Arranger").clicked() {
                            self.arreter_ecoute();
                            self.ouvrir_editeur(&chemin);
                        }
                    });
                }
            }

            // Instruments reconnus
            if self.attente_instruments.is_some() {
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new());
                    ui.label(if crate::instruments::modele_installe() {
                        "Reconnaissance des instruments"
                    } else {
                        "Telechargement du modele de reconnaissance (16 Mo, une seule fois)"
                    });
                });
                ctx.request_repaint();
            }
            if self.detection.is_some() {
                ui.add_space(14.0);
                self.panneau_instruments(ui);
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

fn duree_lisible(secondes: f32) -> String {
    let total = secondes.max(0.0).round() as u32;
    format!("{}:{:02}", total / 60, total % 60)
}

fn dossier_sortie_defaut() -> PathBuf {
    let base = dirs::audio_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("hira-masina")
}
