// Reperage des temps de la musique, pour que les coupes tombent juste.
//
// Methode classique en trois etapes : flux spectral pour reperer les attaques,
// autocorrelation pour trouver la periode, puis recherche de la phase.
use crate::audio::Audio;
use realfft::RealFftPlanner;

const FENETRE: usize = 1024;
const SAUT: usize = 512;
/// Plage de tempos cherchee. En dessous de 60 et au-dela de 200 on sort de ce
/// qui se chante.
const BPM_MIN: f32 = 60.0;
const BPM_MAX: f32 = 200.0;

#[derive(Clone)]
pub struct Grille {
    pub bpm: f32,
    /// Chaque temps, en secondes.
    pub temps: Vec<f32>,
    /// Un temps sur quatre : les debuts de mesure presumes (4/4).
    pub mesures: Vec<f32>,
}

/// Rend None quand la musique n'a pas de pulsation lisible.
pub fn analyser(audio: &Audio) -> Option<Grille> {
    let taux = audio.taux;
    if taux == 0 {
        return None;
    }
    let enveloppe = enveloppe_attaques(audio)?;
    let images_par_seconde = taux as f32 / SAUT as f32;
    if enveloppe.len() < 64 {
        return None;
    }

    // Periode, en images, cherchee par autocorrelation, ponderee autour de
    // 120 bpm. Sans cette ponderation l'autocorrelation choisit souvent la
    // moitie du vrai tempo : sur un chant mesure a 129 bpm elle rendait 64.
    let mut meilleur = (0.0f32, 0.0f32); // (score, bpm)
    let mut bpm = BPM_MIN;
    while bpm <= BPM_MAX {
        let periode = 60.0 * images_par_seconde / bpm;
        let octaves = (bpm / 120.0).log2();
        let poids = (-0.5 * octaves * octaves).exp();
        let score = correlation(&enveloppe, periode) * poids;
        if score > meilleur.0 {
            meilleur = (score, bpm);
        }
        bpm += 0.25;
    }
    if meilleur.0 <= 0.0 {
        return None;
    }
    let bpm = meilleur.1;
    let periode = 60.0 * images_par_seconde / bpm;

    // Suivi des temps par programmation dynamique. Une periode constante et une
    // phase unique ne tiennent pas sur six minutes : la grille se decale. Ici on
    // cherche le meilleur CHEMIN de temps en temps, ce qui suit les variations.
    let images = suivre(&enveloppe, periode, SERRAGE);
    if images.len() < 4 {
        return None;
    }
    let temps: Vec<f32> = images
        .iter()
        .map(|i| *i as f32 / images_par_seconde)
        .collect();

    // Debuts de mesure : parmi les quatre positions possibles en 4/4, celle qui
    // tombe sur les attaques les plus fortes.
    let energie = |depart: usize| -> f32 {
        temps
            .iter()
            .skip(depart)
            .step_by(4)
            .map(|t| {
                let i = (t * images_par_seconde) as usize;
                enveloppe.get(i).copied().unwrap_or(0.0)
            })
            .sum()
    };
    let depart = (0..4).max_by(|a, b| energie(*a).total_cmp(&energie(*b))).unwrap_or(0);
    let mesures = temps.iter().skip(depart).step_by(4).copied().collect();

    Some(Grille { bpm, temps, mesures })
}

/// Fermete du suivi. Plus c'est grand, plus on s'en tient a la periode
/// trouvee ; plus c'est petit, plus on suit les accents au risque de sauter.
const SERRAGE: f32 = 100.0;

/// Suivi des temps par programmation dynamique (methode d'Ellis).
///
/// Pour chaque image on retient le meilleur chemin qui y mene : la somme de
/// l'energie d'attaque recoltee, moins une penalite quand l'ecart au temps
/// precedent s'eloigne de la periode attendue. On remonte ensuite le chemin
/// depuis la fin. Rien n'oblige les temps a etre regulierement espaces, donc
/// un morceau qui accelere ou ralentit reste suivi.
fn suivre(enveloppe: &[f32], periode: f32, serrage: f32) -> Vec<usize> {
    let n = enveloppe.len();
    if n < 8 || periode < 2.0 {
        return Vec::new();
    }
    // Mise a l'echelle : la penalite et l'energie doivent etre comparables.
    let moyenne = enveloppe.iter().sum::<f32>() / n as f32;
    let ecart = (enveloppe
        .iter()
        .map(|v| (v - moyenne) * (v - moyenne))
        .sum::<f32>()
        / n as f32)
        .sqrt()
        .max(1e-6);
    let force: Vec<f32> = enveloppe.iter().map(|v| (v - moyenne) / ecart).collect();

    let ecart_min = ((periode * 0.5).round() as usize).max(1);
    let ecart_max = ((periode * 2.0).round() as usize).max(ecart_min + 1);

    let mut score = vec![0.0f32; n];
    let mut precedent = vec![usize::MAX; n];
    for t in 0..n {
        let mut meilleur = f32::NEG_INFINITY;
        let mut venant = usize::MAX;
        if t >= ecart_min {
            let bas = t.saturating_sub(ecart_max);
            let haut = t - ecart_min;
            for p in bas..=haut {
                let delta = (t - p) as f32;
                let rapport = (delta / periode).ln();
                let valeur = score[p] - serrage * rapport * rapport;
                if valeur > meilleur {
                    meilleur = valeur;
                    venant = p;
                }
            }
        }
        if venant == usize::MAX {
            score[t] = force[t];
        } else {
            score[t] = force[t] + meilleur;
            precedent[t] = venant;
        }
    }

    // On repart du meilleur chemin qui se termine pres de la fin.
    let depart = n.saturating_sub(ecart_max);
    let mut fin = depart;
    for t in depart..n {
        if score[t] > score[fin] {
            fin = t;
        }
    }
    let mut temps = vec![fin];
    let mut courant = fin;
    while precedent[courant] != usize::MAX {
        courant = precedent[courant];
        temps.push(courant);
    }
    temps.reverse();
    temps
}

/// Accroche un instant au point le plus proche, s'il est dans la tolerance.
/// Sinon rend l'instant tel quel : on ne force jamais contre l'oreille.
pub fn accrocher(secondes: f32, points: &[f32], tolerance: f32) -> f32 {
    points
        .iter()
        .copied()
        .min_by(|a, b| (a - secondes).abs().total_cmp(&(b - secondes).abs()))
        .filter(|p| (p - secondes).abs() <= tolerance)
        .unwrap_or(secondes)
}

/// Flux spectral : combien d'energie apparait d'une image a la suivante.
fn enveloppe_attaques(audio: &Audio) -> Option<Vec<f32>> {
    let longueur = audio.canaux.iter().map(|c| c.len()).max().unwrap_or(0);
    if longueur < FENETRE * 4 {
        return None;
    }
    let nb = audio.canaux.len().max(1) as f32;
    let mono: Vec<f32> = (0..longueur)
        .map(|i| {
            audio
                .canaux
                .iter()
                .map(|c| c.get(i).copied().unwrap_or(0.0))
                .sum::<f32>()
                / nb
        })
        .collect();

    let mut planificateur = RealFftPlanner::<f32>::new();
    let transformee = planificateur.plan_fft_forward(FENETRE);
    let fenetre: Vec<f32> = (0..FENETRE)
        .map(|i| {
            0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / FENETRE as f32).cos()
        })
        .collect();

    let mut entree = transformee.make_input_vec();
    let mut sortie = transformee.make_output_vec();
    let mut precedent = vec![0.0f32; sortie.len()];
    let mut brut = Vec::new();

    let mut debut = 0;
    while debut + FENETRE <= mono.len() {
        for i in 0..FENETRE {
            entree[i] = mono[debut + i] * fenetre[i];
        }
        if transformee.process(&mut entree, &mut sortie).is_err() {
            return None;
        }
        let mut flux = 0.0;
        for (i, valeur) in sortie.iter().enumerate() {
            let module = valeur.norm();
            let hausse = module - precedent[i];
            if hausse > 0.0 {
                flux += hausse;
            }
            precedent[i] = module;
        }
        brut.push(flux);
        debut += SAUT;
    }

    // On retire la moyenne glissante (environ une demi-seconde) : ce qui compte
    // est la pointe au-dessus du niveau local, pas le volume de la chanson.
    let demi = (0.25 * audio.taux as f32 / SAUT as f32).round() as usize;
    let demi = demi.max(1);
    let enveloppe: Vec<f32> = brut
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let debut = i.saturating_sub(demi);
            let fin = (i + demi + 1).min(brut.len());
            let moyenne = brut[debut..fin].iter().sum::<f32>() / (fin - debut) as f32;
            (v - moyenne).max(0.0)
        })
        .collect();
    Some(enveloppe)
}

/// Autocorrelation a une periode fractionnaire, par interpolation lineaire.
fn correlation(enveloppe: &[f32], periode: f32) -> f32 {
    if periode < 2.0 || periode as usize >= enveloppe.len() {
        return 0.0;
    }
    let mut total = 0.0;
    let mut compte = 0.0;
    let mut i = 0;
    while (i as f32 + periode) < enveloppe.len() as f32 {
        let cible = i as f32 + periode;
        let bas = cible.floor() as usize;
        let t = cible - bas as f32;
        let suivant = enveloppe.get(bas + 1).copied().unwrap_or(0.0);
        let valeur = enveloppe[bas] * (1.0 - t) + suivant * t;
        total += enveloppe[i] * valeur;
        compte += 1.0;
        i += 1;
    }
    if compte == 0.0 {
        0.0
    } else {
        total / compte
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Une mesure de clics reguliers, comme un metronome.
    fn metronome(bpm: f32, taux: u32, duree: f32) -> Audio {
        let n = (taux as f32 * duree) as usize;
        let mut canal = vec![0.0f32; n];
        let periode = (60.0 / bpm * taux as f32) as usize;
        let mut position = periode / 2;
        while position < n {
            // Un clic court : 5 ms de bruit qui decroit.
            let longueur = (taux as f32 * 0.005) as usize;
            for i in 0..longueur {
                if position + i >= n {
                    break;
                }
                let decroissance = 1.0 - i as f32 / longueur as f32;
                let phase = (i as f32 * 0.7).sin();
                canal[position + i] = phase * decroissance * 0.8;
            }
            position += periode;
        }
        Audio { taux, canaux: vec![canal.clone(), canal] }
    }

    #[test]
    fn retrouve_le_tempo_dun_metronome() {
        let source = metronome(120.0, 44_100, 12.0);
        let grille = analyser(&source).expect("une grille");
        // Le double ou la moitie du tempo reste une grille utilisable.
        let rapport = grille.bpm / 120.0;
        assert!(
            (rapport - 1.0).abs() < 0.04
                || (rapport - 2.0).abs() < 0.08
                || (rapport - 0.5).abs() < 0.02,
            "tempo trouve : {} bpm",
            grille.bpm
        );
    }

    #[test]
    fn les_temps_tombent_sur_les_clics() {
        let source = metronome(100.0, 44_100, 12.0);
        let grille = analyser(&source).expect("une grille");
        // Les clics sont a 0,3 s puis toutes les 0,6 s.
        let ecart = grille
            .temps
            .iter()
            .take(6)
            .map(|t| {
                let k = ((t - 0.3) / 0.6).round();
                ((t - 0.3) - k * 0.6).abs()
            })
            .fold(0.0f32, f32::max);
        assert!(ecart < 0.06, "ecart aux clics : {ecart} s");
    }

    /// Metronome qui derive doucement : 120 bpm au debut, 132 a la fin. C'est le
    /// cas reel decrit par la litterature (un groupe qui accelere), et celui
    /// qu'une grille a periode constante ne tient pas.
    fn metronome_variable(taux: u32) -> (Audio, Vec<f32>) {
        let duree = 16.0;
        let n = (taux as f32 * duree) as usize;
        let mut canal = vec![0.0f32; n];
        let mut instants = Vec::new();
        let mut t = 0.3f32;
        while t < duree {
            let bpm = 120.0 + 12.0 * (t / duree);
            let periode = 60.0 / bpm;
            let position = (t * taux as f32) as usize;
            let longueur = (taux as f32 * 0.006) as usize;
            for k in 0..longueur {
                if position + k >= n {
                    break;
                }
                let decroissance = 1.0 - k as f32 / longueur as f32;
                canal[position + k] = decroissance * 0.8 * if k % 2 == 0 { 1.0 } else { -1.0 };
            }
            instants.push(t);
            t += periode;
        }
        (Audio { taux, canaux: vec![canal.clone(), canal] }, instants)
    }

    #[test]
    fn le_suivi_tient_quand_le_tempo_change() {
        let (source, clics) = metronome_variable(44_100);
        let grille = analyser(&source).expect("une grille");

        // Chaque clic doit avoir un temps proche, a un quart de temps pres.
        let mut pire = 0.0f32;
        let mut pire_instant = 0.0f32;
        for clic in &clics {
            let plus_proche = grille
                .temps
                .iter()
                .map(|t| (t - clic).abs())
                .fold(f32::MAX, f32::min);
            if plus_proche > pire {
                pire = plus_proche;
                pire_instant = *clic;
            }
        }
        assert!(
            pire < 0.12,
            "a {pire_instant:.1} s, le temps le plus proche est a {:.0} ms du clic",
            pire * 1000.0
        );
    }

    #[test]
    fn accrocher_respecte_la_tolerance() {
        let points = vec![1.0, 2.0, 3.0];
        assert_eq!(accrocher(2.05, &points, 0.1), 2.0);
        // Trop loin : on ne touche pas a l'instant demande.
        assert_eq!(accrocher(2.5, &points, 0.1), 2.5);
    }

    #[test]
    fn un_fichier_trop_court_na_pas_de_grille() {
        let source = Audio { taux: 44_100, canaux: vec![vec![0.0; 100]] };
        assert!(analyser(&source).is_none());
    }
}
