// Editeur de playback : on voit la chanson, on marque une partie, on la repete.
//
// Chaque retouche s'applique a l'audio de travail et s'empile dans l'historique,
// ce qui rend « Annuler » gratuit. Les calculs longs partent dans un fil pour
// que la fenetre ne se figent pas.
use crate::arrangement::{self, Segment};
use crate::audio::{self, Audio};
use crate::etirement;
use crate::forme_onde::{FormeOnde, Geste};
use crate::instruments::{self, Detection};
use crate::lecture::Lecteur;
use crate::tempo::{self, Grille};
use crate::rejouer::{self, Instrument};
use crate::rythmique::{self, Motif};
use crate::versions::{self, Version};
use anyhow::Result;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;

/// Profondeur de l'historique : cinq retours en arriere suffisent largement et
/// gardent la memoire sous controle (un playback de 4 min pese 85 Mo en f32).
const PROFONDEUR_HISTORIQUE: usize = 5;

pub struct Editeur {
    source: PathBuf,
    travail: Audio,
    historique: Vec<Audio>,
    onde: FormeOnde,
    lecteur: Option<Lecteur>,
    grille: Option<Grille>,

    tete: f32,
    selection: Option<(f32, f32)>,
    accrochage: Accrochage,

    fois: usize,
    silence: f32,
    fondu: f32,
    demi_tons: f32,
    vitesse: f32,

    calcul: Option<Receiver<Result<Audio>>>,
    etat_calcul: String,
    /// Avancement du calcul en cours, en milliemes.
    avancement_calcul: Arc<AtomicU32>,
    /// Reconnaissance d'instruments de la piste en cours.
    attente_instruments: Option<Receiver<Result<Detection>>>,
    detection: Option<Detection>,
    /// Version en cours de fabrication, puis celle qui est appliquee : elle
    /// sert a nommer le fichier et a dire a l'utilisateur ou il en est.
    version_en_cours: Option<&'static Version>,
    /// Ce qui a ete applique : (nom affiche, etiquette pour le nom de fichier).
    applique: Option<(String, String)>,
    niveau_rythme: f32,
    message: Option<String>,
    erreur: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Accrochage {
    Aucun,
    Temps,
    Mesures,
}

impl Editeur {
    pub fn ouvrir(chemin: &Path) -> Result<Self> {
        let travail = audio::lire(chemin)?;
        let onde = FormeOnde::nouvelle(&travail);
        let grille = tempo::analyser(&travail);
        let lecteur = Lecteur::ouvrir(&travail).ok();
        Ok(Self {
            source: chemin.to_path_buf(),
            travail,
            historique: Vec::new(),
            onde,
            lecteur,
            grille,
            tete: 0.0,
            selection: None,
            accrochage: Accrochage::Mesures,
            fois: 3,
            silence: 2.0,
            fondu: 2.0,
            demi_tons: 0.0,
            vitesse: 1.0,
            calcul: None,
            etat_calcul: String::new(),
            avancement_calcul: Arc::new(AtomicU32::new(0)),
            attente_instruments: None,
            detection: None,
            version_en_cours: None,
            applique: None,
            niveau_rythme: 0.6,
            message: None,
            erreur: None,
        })
    }

    fn taux(&self) -> u32 {
        self.travail.taux.max(1)
    }

    fn duree(&self) -> f32 {
        self.travail.duree_secondes()
    }

    /// Points d'accrochage actifs.
    fn reperes(&self) -> &[f32] {
        match (&self.grille, self.accrochage) {
            (Some(g), Accrochage::Temps) => &g.temps,
            (Some(g), Accrochage::Mesures) => &g.mesures,
            _ => &[],
        }
    }

    fn accrocher(&self, secondes: f32) -> f32 {
        let points = self.reperes();
        if points.is_empty() {
            return secondes;
        }
        // Tolerance : un demi-temps, sinon on tire la coupe trop loin.
        let tolerance = self
            .grille
            .as_ref()
            .map(|g| 30.0 / g.bpm)
            .unwrap_or(0.1);
        tempo::accrocher(secondes, points, tolerance)
    }

    /// Remplace l'audio de travail et rafraichit tout ce qui en depend.
    fn remplacer(&mut self, nouveau: Audio) {
        if self.historique.len() >= PROFONDEUR_HISTORIQUE {
            self.historique.remove(0);
        }
        self.historique.push(std::mem::replace(&mut self.travail, nouveau));
        self.rafraichir();
    }

    fn rafraichir(&mut self) {
        // La piste a change : l'ancienne reconnaissance ne la decrit plus.
        self.detection = None;
        self.onde = FormeOnde::nouvelle(&self.travail);
        self.grille = tempo::analyser(&self.travail);
        if let Some(lecteur) = &self.lecteur {
            lecteur.arreter();
        }
        self.lecteur = Lecteur::ouvrir(&self.travail).ok();
        let duree = self.duree();
        self.tete = self.tete.min(duree);
        self.selection = self
            .selection
            .map(|(d, f)| (d.min(duree), f.min(duree)))
            .filter(|(d, f)| f - d > 0.01);
    }

    /// Pose le debut de la selection la ou en est la lecture.
    fn poser_debut(&mut self) {
        let debut = self.accrocher(self.tete);
        let fin = match self.selection {
            Some((_, f)) if f > debut + 0.1 => f,
            _ => self.duree(),
        };
        self.selection = Some((debut, fin));
    }

    /// Pose la fin de la selection la ou en est la lecture.
    fn poser_fin(&mut self) {
        let fin = self.accrocher(self.tete);
        let debut = match self.selection {
            Some((d, _)) if d < fin - 0.1 => d,
            _ => 0.0,
        };
        self.selection = Some((debut, fin));
    }

    fn section(&self) -> Option<Segment> {
        let (debut, fin) = self.selection?;
        let taux = self.taux();
        let segment = Segment {
            debut: arrangement::en_echantillons(debut, taux),
            fin: arrangement::en_echantillons(fin, taux),
        };
        (segment.longueur() > 0).then_some(segment)
    }

    fn fondu_echantillons(&self) -> usize {
        arrangement::en_echantillons(arrangement::FONDU_DEFAUT, self.taux())
    }

    /// Lance un calcul long dans un fil. Le travail recoit un rappel pour dire
    /// ou il en est : certaines versions demandent une bonne minute.
    fn calculer<F>(&mut self, etat: &str, travail: F)
    where
        F: FnOnce(&dyn Fn(f32)) -> Result<Audio> + Send + 'static,
    {
        let (envoi, reception) = channel();
        self.etat_calcul = etat.to_string();
        self.message = None;
        self.erreur = None;
        self.avancement_calcul.store(0, Ordering::Relaxed);
        let compteur = self.avancement_calcul.clone();
        std::thread::Builder::new()
            .name("retouche".into())
            .spawn(move || {
                let resultat = travail(&|fraction| {
                    compteur.store((fraction.clamp(0.0, 1.0) * 1000.0) as u32, Ordering::Relaxed);
                });
                let _ = envoi.send(resultat);
            })
            .expect("creation du fil de retouche");
        self.calcul = Some(reception);
    }

    fn recolter(&mut self) {
        let Some(reception) = &self.calcul else { return };
        match reception.try_recv() {
            Ok(Ok(audio)) => {
                self.calcul = None;
                self.etat_calcul.clear();
                self.remplacer(audio);
                // Sans cette phrase, on croit que le fichier est ecrit alors
                // qu'il n'existe qu'en memoire.
                self.message = Some(format!(
                    "{} Ecoutez, puis cliquez sur « Enregistrer » pour en faire un fichier.",
                    match &self.applique {
                        Some((nom, _)) => format!("« {nom} » applique."),
                        None => "Retouche appliquee.".into(),
                    }
                ));
            }
            Ok(Err(e)) => {
                self.calcul = None;
                self.etat_calcul.clear();
                self.version_en_cours = None;
                self.applique = None;
                self.erreur = Some(format!("{e:#}"));
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.calcul = None;
                self.etat_calcul.clear();
                self.erreur = Some("le calcul s'est interrompu".into());
            }
        }
    }

    fn occupe(&self) -> bool {
        self.calcul.is_some()
    }

    /// Lance la reconnaissance sur la piste de travail, dans un fil.
    fn demander_instruments(&mut self, ctx: &egui::Context) {
        let (envoi, reception) = channel();
        // La piste est deja decodee en memoire : pas besoin de relire le fichier.
        let piste = self.travail.clone();
        let contexte = ctx.clone();
        self.detection = None;
        self.erreur = None;
        let lance = std::thread::Builder::new()
            .name("instruments".into())
            .spawn(move || {
                let _ = envoi.send(instruments::analyser(&piste, &|_| {}, &|_| {}, &|| false));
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
            Ok(Ok(detection)) => {
                self.attente_instruments = None;
                self.detection = Some(detection);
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

    fn outils_instrument(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("L'instrument").strong());
            if ui
                .add_enabled(
                    self.attente_instruments.is_none(),
                    egui::Button::new("Quel instrument ? Que proposer ?"),
                )
                .on_hover_text("Reconnait les instruments de ce playback et propose d'autres versions")
                .clicked()
            {
                let ctx = ui.ctx().clone();
                self.demander_instruments(&ctx);
            }
            if self.attente_instruments.is_some() {
                ui.add(egui::Spinner::new());
                ui.label(
                    egui::RichText::new(if instruments::modele_installe() {
                        "reconnaissance en cours"
                    } else {
                        "telechargement du modele (16 Mo, une seule fois)"
                    })
                    .weak()
                    .small(),
                );
            }
        });
        if let Some(detection) = &self.detection {
            ui.add_space(6.0);
            instruments::panneau(ui, "Ce que le modele entend", detection);
        }
    }

    pub fn afficher(&mut self, ui: &mut egui::Ui) {
        self.recolter();
        self.recolter_instruments();
        if self.attente_instruments.is_some() {
            ui.ctx().request_repaint();
        }
        if self.occupe() {
            ui.ctx().request_repaint();
        }
        if self.lecteur.as_ref().is_some_and(|l| l.en_lecture()) {
            ui.ctx().request_repaint();
        }

        if let Some(lecteur) = &self.lecteur {
            if lecteur.en_lecture() {
                self.tete = lecteur.position_secondes();
            }
        }

        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(nom_court(&self.source)).strong());
            ui.label(
                egui::RichText::new(format!("{}  ·  {}", duree_lisible(self.duree()), self.tempo_lisible()))
                    .weak()
                    .small(),
            );
        });
        ui.add_space(8.0);

        // Forme d'onde et selection.
        let reperes = self.reperes().to_vec();
        let selection = self.selection;
        let tete = self.tete;
        if let Some(geste) = self.onde.dessiner(ui, 118.0, tete, selection, &reperes) {
            match geste {
                Geste::Placer(secondes) => {
                    self.tete = self.accrocher(secondes);
                    if let Some(lecteur) = &self.lecteur {
                        if lecteur.en_lecture() {
                            lecteur.jouer_depuis(self.tete);
                        }
                    }
                }
                Geste::Selectionner(debut, fin) => {
                    self.selection = Some((self.accrocher(debut), self.accrocher(fin)));
                }
            }
        }

        ui.add_space(6.0);
        self.barre_lecture(ui);
        ui.add_space(10.0);
        ui.separator();
        ui.add_space(10.0);

        if self.occupe() {
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new());
                ui.label(&self.etat_calcul);
            });
            let fraction = self.avancement_calcul.load(Ordering::Relaxed) as f32 / 1000.0;
            if fraction > 0.0 {
                ui.add(egui::ProgressBar::new(fraction).show_percentage());
            }
            ui.add_space(10.0);
        }

        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.add_enabled_ui(!self.occupe(), |ui| {
                self.outils_versions(ui);
                ui.add_space(12.0);
                self.outils_rythmique(ui);
                ui.add_space(12.0);
                self.outils_rejouer(ui);
                ui.add_space(12.0);
                self.outils_section(ui);
                ui.add_space(12.0);
                self.outils_son(ui);
                ui.add_space(12.0);
                self.outils_fichier(ui);
                ui.add_space(12.0);
                // En dernier : son panneau est long et poussait tout le reste
                // hors de l'ecran.
                self.outils_instrument(ui);
            });
        });

        if let Some(message) = &self.message {
            ui.add_space(10.0);
            ui.label(egui::RichText::new(message).color(ui.visuals().hyperlink_color));
        }
        if let Some(erreur) = self.erreur.clone() {
            ui.add_space(10.0);
            egui::Frame::group(ui.style())
                .fill(ui.visuals().error_fg_color.gamma_multiply(0.12))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        egui::RichText::new("Echec")
                            .strong()
                            .color(ui.visuals().error_fg_color),
                    );
                    ui.label(erreur);
                });
        }
    }

    fn tempo_lisible(&self) -> String {
        match &self.grille {
            Some(g) => format!("{:.0} bpm", g.bpm),
            None => "tempo non trouve".into(),
        }
    }

    fn barre_lecture(&mut self, ui: &mut egui::Ui) {
        let en_lecture = self.lecteur.as_ref().is_some_and(|l| l.en_lecture());
        ui.horizontal(|ui| {
            if self.lecteur.is_none() {
                ui.label(
                    egui::RichText::new("Pas de sortie audio : l'ecoute est indisponible.")
                        .weak()
                        .small(),
                );
                return;
            }
            if ui.button(if en_lecture { "  Pause  " } else { "  Ecouter  " }).clicked() {
                let lecteur = self.lecteur.as_ref().unwrap();
                if en_lecture {
                    lecteur.arreter();
                } else {
                    lecteur.jouer_depuis(self.tete);
                }
            }
            let a_selection = self.selection.is_some();
            if ui
                .add_enabled(a_selection, egui::Button::new("Boucler la selection"))
                .on_hover_text("Rejoue la partie choisie sans arret : c'est comme ca qu'on juge une reprise")
                .clicked()
            {
                if let (Some((debut, fin)), Some(lecteur)) = (self.selection, &self.lecteur) {
                    lecteur.boucler(debut, fin);
                }
            }
            if ui.button("Debut").clicked() {
                self.tete = 0.0;
                if let Some(lecteur) = &self.lecteur {
                    lecteur.arreter();
                }
            }
            ui.label(
                egui::RichText::new(match self.selection {
                    Some((debut, fin)) => format!(
                        "selection {} \u{2192} {}  ({})",
                        duree_lisible(debut),
                        duree_lisible(fin),
                        duree_lisible(fin - debut)
                    ),
                    None => "aucune partie choisie".into(),
                })
                .weak()
                .small(),
            );
        });

        // Marquer la partie a l'oreille : on ecoute, et on pose les bornes au
        // passage. Plus sur que de viser au glisser sur six minutes de musique.
        ui.horizontal(|ui| {
            ui.label("Marquer la partie :");
            if ui
                .button("Debut ici")
                .on_hover_text("Place le debut de la partie la ou en est la lecture")
                .clicked()
            {
                self.poser_debut();
            }
            if ui
                .button("Fin ici")
                .on_hover_text("Place la fin de la partie la ou en est la lecture")
                .clicked()
            {
                self.poser_fin();
            }
            if ui
                .add_enabled(self.selection.is_some(), egui::Button::new("Effacer"))
                .clicked()
            {
                self.selection = None;
            }
            ui.label(
                egui::RichText::new("ou glissez sur l'onde")
                    .weak()
                    .small(),
            );
        });

        ui.horizontal(|ui| {
            ui.label("Accrocher les coupes :");
            ui.selectable_value(&mut self.accrochage, Accrochage::Mesures, "mesures");
            ui.selectable_value(&mut self.accrochage, Accrochage::Temps, "temps");
            ui.selectable_value(&mut self.accrochage, Accrochage::Aucun, "libre");
        });
    }

    fn outils_versions(&mut self, ui: &mut egui::Ui) {
        ui.label(egui::RichText::new("Une autre version de ce playback").strong());
        ui.label(
            egui::RichText::new(
                "un clic, et vous l'ecoutez. Annuler revient en arriere.",
            )
            .weak()
            .small(),
        );
        ui.add_space(4.0);

        // On note le choix, puis on agit : impossible d'appeler self.calculer
        // depuis l'interieur de la fermeture qui emprunte deja l'interface.
        let mut choisie: Option<&'static Version> = None;
        for version in versions::VERSIONS {
            ui.horizontal(|ui| {
                if ui
                    .add_sized([190.0, 24.0], egui::Button::new(version.nom))
                    .on_hover_text(version.pour)
                    .clicked()
                {
                    choisie = Some(version);
                }
                ui.label(egui::RichText::new(version.resume()).weak().small());
            });
        }

        if let Some(version) = choisie {
            let audio = self.travail.clone();
            self.version_en_cours = Some(version);
            self.applique = Some((version.nom.to_string(), versions::etiquette(version)));
            self.calculer(&format!("Version {}", version.nom), move |avancement| {
                versions::produire(&audio, version, avancement, &|| false)
            });
        }
    }

    fn outils_rejouer(&mut self, ui: &mut egui::Ui) {
        ui.label(egui::RichText::new("Rejouer sur un autre instrument").strong());
        ui.label(
            egui::RichText::new(
                "les notes sont relues puis confiees a un autre instrument : c'est une vraie autre version, pas un filtre",
            )
            .weak()
            .small(),
        );
        if !crate::transcription::disponible() {
            ui.label(
                egui::RichText::new(
                    "indisponible : basic-pitch manque. Lancez ./scripts/installer.sh",
                )
                .weak()
                .small()
                .color(ui.visuals().warn_fg_color),
            );
            return;
        }
        ui.add_space(4.0);

        let mut choisi: Option<&'static Instrument> = None;
        for groupe in rejouer::INSTRUMENTS.chunks(4) {
            ui.horizontal_wrapped(|ui| {
                for instrument in groupe {
                    if ui
                        .add_sized([150.0, 24.0], egui::Button::new(instrument.nom))
                        .on_hover_text(instrument.pour)
                        .clicked()
                    {
                        choisi = Some(instrument);
                    }
                }
            });
        }

        if let Some(instrument) = choisi {
            let banque = crate::moteur::modele::dossier_modeles().join("FluidR3_GM.sf2");
            if !banque.exists() {
                self.erreur = Some(format!(
                    "banque de sons absente. Attendue dans {}",
                    banque.display()
                ));
                return;
            }
            let audio = self.travail.clone();
            self.applique = Some((
                format!("{} seul", instrument.nom),
                instrument.nom.to_lowercase().replace(' ', "-"),
            ));
            self.calculer(
                &format!("Transcription puis {} (une a deux minutes)", instrument.nom),
                move |avancement| {
                    crate::transcription::rejouer_sur(&audio, instrument, &banque, avancement)
                },
            );
        }
    }

    fn outils_rythmique(&mut self, ui: &mut egui::Ui) {
        ui.label(egui::RichText::new("Ajouter une rythmique").strong());
        ui.label(
            egui::RichText::new(
                "calee sur les temps reels de la chanson ; sa vitesse ne change pas",
            )
            .weak()
            .small(),
        );
        ui.add_space(4.0);
        ui.add(
            egui::Slider::new(&mut self.niveau_rythme, 0.2..=1.5).text("niveau"),
        );

        let mut choisi: Option<&'static Motif> = None;
        for motif in rythmique::MOTIFS {
            ui.horizontal(|ui| {
                if ui
                    .add_sized([190.0, 24.0], egui::Button::new(motif.nom))
                    .on_hover_text(motif.pour)
                    .clicked()
                {
                    choisi = Some(motif);
                }
                ui.add(egui::Label::new(egui::RichText::new(motif.pour).weak().small()).truncate());
            });
        }

        if let Some(motif) = choisi {
            let banque = crate::moteur::modele::dossier_modeles().join("FluidR3_GM.sf2");
            if !banque.exists() {
                self.erreur = Some(format!(
                    "banque de sons absente. Attendue dans {}",
                    banque.display()
                ));
                return;
            }
            let Some(grille) = self.grille.clone() else {
                self.erreur = Some("aucune pulsation lisible dans cette chanson".into());
                return;
            };
            let audio = self.travail.clone();
            let niveau = self.niveau_rythme;
            self.applique = Some((
                format!("Rythmique {}", motif.nom),
                format!("rythme-{}", motif.nom.to_lowercase()),
            ));
            self.calculer(&format!("Rythmique {}", motif.nom), move |avancement| {
                rythmique::ajouter(&audio, &grille, motif, &banque, niveau, avancement)
            });
        }

        // Le bouton d'enregistrement sert aux versions comme aux rythmiques.
        if let Some((nom, _)) = self.applique.clone() {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.button(format!("  Enregistrer « {nom} »  ")).clicked() {
                    match self.enregistrer() {
                        Ok(chemin) => {
                            self.message = Some(format!("Ecrit dans {}", chemin.display()));
                            self.erreur = None;
                        }
                        Err(e) => self.erreur = Some(format!("{e:#}")),
                    }
                }
                ui.label(
                    egui::RichText::new("sinon cela reste en memoire et sera perdu")
                        .weak()
                        .small(),
                );
            });
        }
    }

    fn outils_section(&mut self, ui: &mut egui::Ui) {
        ui.label(egui::RichText::new("La partie choisie").strong());
        ui.add_space(4.0);
        let a_selection = self.section().is_some();

        ui.horizontal(|ui| {
            ui.add(egui::Slider::new(&mut self.fois, 1..=8).text("fois"));
            if ui
                .add_enabled(a_selection && self.fois > 1, egui::Button::new("Repeter"))
                .clicked()
            {
                if let Some(section) = self.section() {
                    let audio = self.travail.clone();
                    let fois = self.fois;
                    let fondu = self.fondu_echantillons();
                    self.calculer("Repetition de la partie choisie", move |_| {
                        Ok(arrangement::repeter(&audio, section, fois, fondu))
                    });
                }
            }
            if ui
                .add_enabled(a_selection, egui::Button::new("Ne garder que ca"))
                .clicked()
            {
                if let Some(section) = self.section() {
                    let audio = self.travail.clone();
                    self.calculer("Decoupe", move |_| Ok(arrangement::rogner(&audio, section)));
                }
            }
        });

        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.add(
                egui::Slider::new(&mut self.silence, 0.5..=10.0)
                    .suffix(" s")
                    .text("silence"),
            );
            if ui
                .button("Inserer a la tete de lecture")
                .on_hover_text("Pour laisser la place a quelques mots entre deux parties")
                .clicked()
            {
                let audio = self.travail.clone();
                let taux = self.taux();
                let position = arrangement::en_echantillons(self.tete, taux);
                let duree = arrangement::en_echantillons(self.silence, taux);
                self.calculer("Insertion du silence", move |_| {
                    Ok(arrangement::inserer_silence(&audio, position, duree))
                });
            }
        });
    }

    fn outils_son(&mut self, ui: &mut egui::Ui) {
        ui.label(egui::RichText::new("Le son de toute la piste").strong());
        ui.add_space(4.0);

        ui.add(
            egui::Slider::new(&mut self.demi_tons, -6.0..=6.0)
                .step_by(1.0)
                .suffix(" demi-tons")
                .text("tonalite"),
        );
        ui.add(
            egui::Slider::new(&mut self.vitesse, 0.7..=1.3)
                .step_by(0.01)
                .text("vitesse"),
        );
        ui.horizontal(|ui| {
            let a_changer = self.demi_tons.abs() > 0.01 || (self.vitesse - 1.0).abs() > 0.005;
            if ui
                .add_enabled(a_changer, egui::Button::new("Appliquer"))
                .on_hover_text("La tonalite ne touche pas la vitesse, et inversement")
                .clicked()
            {
                let audio = self.travail.clone();
                let (vitesse, demi_tons) = (self.vitesse, self.demi_tons);
                self.calculer("Changement de tonalite et de vitesse", move |_| {
                    etirement::transformer(&audio, vitesse, demi_tons)
                });
            }
            if ui.add_enabled(a_changer, egui::Button::new("Remettre a zero")).clicked() {
                self.demi_tons = 0.0;
                self.vitesse = 1.0;
            }
        });

        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.add(
                egui::Slider::new(&mut self.fondu, 0.2..=8.0)
                    .suffix(" s")
                    .text("fondu"),
            );
            if ui.button("Entree").clicked() {
                let mut audio = self.travail.clone();
                let duree = arrangement::en_echantillons(self.fondu, self.taux());
                self.calculer("Fondu d'entree", move |_| {
                    arrangement::fondu_entree(&mut audio, duree);
                    Ok(audio)
                });
            }
            if ui.button("Sortie").clicked() {
                let mut audio = self.travail.clone();
                let duree = arrangement::en_echantillons(self.fondu, self.taux());
                self.calculer("Fondu de sortie", move |_| {
                    arrangement::fondu_sortie(&mut audio, duree);
                    Ok(audio)
                });
            }
        });
    }

    fn outils_fichier(&mut self, ui: &mut egui::Ui) {
        ui.label(egui::RichText::new("Le fichier").strong());
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if ui
                .button("Coller un autre playback a la fin")
                .on_hover_text("Pour enchainer plusieurs chants en un seul fichier")
                .clicked()
            {
                if let Some(autre) = rfd::FileDialog::new()
                    .add_filter("Audio", crate::app::EXTENSIONS)
                    .pick_file()
                {
                    let audio = self.travail.clone();
                    let fondu = arrangement::en_echantillons(1.0, self.taux());
                    self.calculer("Collage des deux playbacks", move |_| {
                        let second = audio::lire(&autre)?;
                        Ok(arrangement::coller(&audio, &second, fondu))
                    });
                }
            }
            if ui
                .add_enabled(!self.historique.is_empty(), egui::Button::new("Annuler"))
                .clicked()
            {
                if let Some(precedent) = self.historique.pop() {
                    self.travail = precedent;
                    self.applique = None;
                    self.rafraichir();
                    self.message = Some("Retouche annulee".into());
                }
            }
        });

        ui.add_space(6.0);
        if ui.button("  Enregistrer le playback arrange  ").clicked() {
            match self.enregistrer() {
                Ok(chemin) => {
                    self.message = Some(format!("Ecrit dans {}", chemin.display()));
                    self.erreur = None;
                }
                Err(e) => self.erreur = Some(format!("{e:#}")),
            }
        }
    }

    fn enregistrer(&self) -> Result<PathBuf> {
        let mut tronc = self
            .source
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "playback".into());
        // On retrouve ainsi le fichier a son nom : "...-rythmee-1.mp3".
        if let Some((_, etiquette)) = &self.applique {
            tronc = format!("{tronc}-{etiquette}");
        }
        let dossier = self.source.parent().unwrap_or(Path::new("."));
        // On n'ecrase jamais la source : on numerote.
        let mut numero = 1;
        let chemin = loop {
            let essai = dossier.join(format!("{tronc}-{numero}.mp3"));
            if !essai.exists() {
                break essai;
            }
            numero += 1;
        };
        audio::ecrire_mp3(&chemin, &self.travail)?;
        Ok(chemin)
    }
}

fn nom_court(chemin: &Path) -> String {
    chemin
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| chemin.display().to_string())
}

fn duree_lisible(secondes: f32) -> String {
    let total = secondes.max(0.0).round() as u32;
    format!("{}:{:02}", total / 60, total % 60)
}
