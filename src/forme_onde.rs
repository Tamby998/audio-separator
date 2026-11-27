// Forme d'onde cliquable : on voit la chanson, on glisse pour marquer la partie
// a repeter.
use crate::audio::Audio;

/// Resolution de l'apercu. On calcule les cretes une seule fois a cette
/// finesse, puis on les regroupe selon la largeur disponible a l'ecran.
const COLONNES: usize = 4096;

/// Ce que l'utilisateur vient de faire sur la forme d'onde, en secondes.
pub enum Geste {
    /// Clic simple : deplacer la tete de lecture.
    Placer(f32),
    /// Glisser : debut et fin de la selection, deja remis dans l'ordre.
    Selectionner(f32, f32),
}

pub struct FormeOnde {
    /// Pour chaque colonne : le minimum et le maximum du signal.
    cretes: Vec<(f32, f32)>,
    pub duree: f32,
    /// Point ou le glisser a commence, en secondes.
    ancre: Option<f32>,
}

impl FormeOnde {
    pub fn nouvelle(audio: &Audio) -> Self {
        let longueur = audio.canaux.iter().map(|c| c.len()).max().unwrap_or(0);
        let duree = audio.duree_secondes();
        if longueur == 0 {
            return Self { cretes: Vec::new(), duree: 0.0, ancre: None };
        }

        let par_colonne = longueur.div_ceil(COLONNES).max(1);
        let mut cretes = Vec::with_capacity(longueur.div_ceil(par_colonne));
        let mut debut = 0;
        while debut < longueur {
            let fin = (debut + par_colonne).min(longueur);
            let mut bas = 0.0f32;
            let mut haut = 0.0f32;
            for canal in &audio.canaux {
                for v in &canal[debut.min(canal.len())..fin.min(canal.len())] {
                    bas = bas.min(*v);
                    haut = haut.max(*v);
                }
            }
            cretes.push((bas, haut));
            debut = fin;
        }
        Self { cretes, duree, ancre: None }
    }

    /// Dessine la forme d'onde et rend le geste de l'utilisateur, s'il y en a un.
    pub fn dessiner(
        &mut self,
        ui: &mut egui::Ui,
        hauteur: f32,
        tete: f32,
        selection: Option<(f32, f32)>,
        reperes: &[f32],
    ) -> Option<Geste> {
        let largeur = ui.available_width();
        let (rectangle, reponse) = ui.allocate_exact_size(
            egui::vec2(largeur, hauteur),
            egui::Sense::click_and_drag(),
        );
        let peintre = ui.painter_at(rectangle);
        let visuels = ui.visuals();

        peintre.rect_filled(rectangle, 4.0, visuels.extreme_bg_color);
        if self.cretes.is_empty() || self.duree <= 0.0 {
            return None;
        }

        let en_x = |secondes: f32| -> f32 {
            rectangle.left() + (secondes / self.duree).clamp(0.0, 1.0) * rectangle.width()
        };
        let en_secondes = |x: f32| -> f32 {
            ((x - rectangle.left()) / rectangle.width()).clamp(0.0, 1.0) * self.duree
        };

        // Zone selectionnee, peinte sous l'onde.
        if let Some((debut, fin)) = selection {
            let (debut, fin) = (debut.min(fin), debut.max(fin));
            let zone = egui::Rect::from_x_y_ranges(
                en_x(debut)..=en_x(fin),
                rectangle.y_range(),
            );
            peintre.rect_filled(zone, 0.0, visuels.selection.bg_fill.gamma_multiply(0.35));
        }

        // Reperes de temps de la musique : des traits discrets.
        let couleur_repere = visuels.weak_text_color().gamma_multiply(0.5);
        for repere in reperes {
            let x = en_x(*repere);
            peintre.line_segment(
                [egui::pos2(x, rectangle.bottom() - 6.0), egui::pos2(x, rectangle.bottom())],
                egui::Stroke::new(1.0, couleur_repere),
            );
        }

        // L'onde : une barre verticale par pixel, regroupee depuis les cretes.
        let milieu = rectangle.center().y;
        let demi = rectangle.height() * 0.5 - 4.0;
        let pixels = rectangle.width().max(1.0) as usize;
        let couleur = visuels.text_color().gamma_multiply(0.8);
        for pixel in 0..pixels {
            let depart = pixel * self.cretes.len() / pixels;
            let arrivee = ((pixel + 1) * self.cretes.len() / pixels).max(depart + 1);
            let mut bas = 0.0f32;
            let mut haut = 0.0f32;
            for (b, h) in &self.cretes[depart.min(self.cretes.len())..arrivee.min(self.cretes.len())]
            {
                bas = bas.min(*b);
                haut = haut.max(*h);
            }
            let x = rectangle.left() + pixel as f32;
            peintre.line_segment(
                [
                    egui::pos2(x, milieu - haut * demi),
                    egui::pos2(x, milieu - bas * demi),
                ],
                egui::Stroke::new(1.0, couleur),
            );
        }

        // Bornes de la selection, bien visibles.
        if let Some((debut, fin)) = selection {
            let trait_borne = egui::Stroke::new(1.5, visuels.selection.stroke.color);
            for borne in [debut.min(fin), debut.max(fin)] {
                let x = en_x(borne);
                peintre.line_segment(
                    [egui::pos2(x, rectangle.top()), egui::pos2(x, rectangle.bottom())],
                    trait_borne,
                );
            }
        }

        // Tete de lecture.
        let x = en_x(tete);
        peintre.line_segment(
            [egui::pos2(x, rectangle.top()), egui::pos2(x, rectangle.bottom())],
            egui::Stroke::new(2.0, visuels.warn_fg_color),
        );

        // Gestes. Le glisser prime sur le clic.
        // On garde nous-memes le point de depart : interact_pointer_pos rend la
        // position courante, et drag_delta l'ecart d'une seule image.
        if reponse.drag_started() {
            self.ancre = reponse.interact_pointer_pos().map(|p| en_secondes(p.x));
        }
        let mut geste = None;
        if reponse.dragged() || reponse.drag_stopped() {
            // Sur l'image du relachement, interact_pointer_pos rend None parce que
            // le bouton n'est plus enfonce : sans ce repli, la selection finale
            // etait perdue juste au moment de lacher.
            let position = reponse
                .interact_pointer_pos()
                .or_else(|| ui.ctx().pointer_latest_pos());
            if let (Some(depart), Some(position)) = (self.ancre, position) {
                let arrivee = en_secondes(position.x);
                // Moins de 50 ms : c'est un clic, pas une selection.
                if (depart - arrivee).abs() > 0.05 {
                    geste = Some(Geste::Selectionner(
                        depart.min(arrivee),
                        depart.max(arrivee),
                    ));
                }
            }
        }
        if reponse.drag_stopped() {
            self.ancre = None;
        }
        if geste.is_none() && reponse.clicked() {
            if let Some(position) = reponse.interact_pointer_pos() {
                geste = Some(Geste::Placer(en_secondes(position.x)));
            }
        }
        geste
    }
}
