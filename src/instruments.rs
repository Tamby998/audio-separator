// Reconnaissance des instruments d'un playback, et suggestions d'autres versions.
//
// Le modele est YAMNet (Google, AudioSet) : il rend un score pour 521 sortes de
// sons, toutes les 0,48 s. On ne garde que les classes d'instruments, qu'on
// regroupe en familles.
//
// Ce module ne touche pas a src/moteur : il charge son propre reseau par ort et
// reutilise seulement le telechargeur de modeles.
use crate::audio::{self, Audio};
use crate::moteur::modele::{self, Telechargement};
use anyhow::{anyhow, Result};
use ort::session::{builder::GraphOptimizationLevel, Session};
use ort::value::Tensor;
use std::path::Path;

/// Table des 521 classes, telle que Google la publie avec le modele
/// (yamnet_class_map.csv, Apache 2.0). Embarquee pour que le resultat reste
/// lisible sans fichier a cote de l'executable.
const TABLE_CLASSES: &str = include_str!("yamnet_classes.csv");

/// Nom lisible d'une classe YAMNet.
pub fn nom_classe(indice: usize) -> &'static str {
    TABLE_CLASSES
        .lines()
        .skip(1)
        .filter_map(|ligne| {
            // index,mid,display_name ; le nom peut etre entre guillemets et
            // contenir des virgules.
            let mut parts = ligne.splitn(3, ',');
            let i: usize = parts.next()?.parse().ok()?;
            let _mid = parts.next()?;
            Some((i, parts.next()?.trim_matches('"')))
        })
        .find(|(i, _)| *i == indice)
        .map(|(_, nom)| nom)
        .unwrap_or("?")
}

/// YAMNet ne travaille qu'a 16 kHz, en mono.
pub const TAUX_YAMNET: u32 = 16_000;

/// Longueur d'un morceau soumis au reseau : 15 s. Assez long pour etre
/// efficace, assez court pour garder la memoire sous controle.
const BLOC: usize = TAUX_YAMNET as usize * 15;

pub const MODELE: Telechargement = Telechargement {
    nom: "YAMNet (reconnaissance d'instruments)",
    fichier: "yamnet.onnx",
    octets: 16_093_355,
    sources: &["https://huggingface.co/audiomagic/yamnet-onnx/resolve/main/yamnet.onnx"],
};

/// Une famille d'instruments et les classes YAMNet qui la composent.
/// Les indices viennent de yamnet_class_map.csv.
struct Famille {
    nom: &'static str,
    classes: &'static [usize],
    /// Vrai pour ce qui accompagne toujours : on ne propose pas de le remplacer.
    accompagnement: bool,
    /// Vers quoi orienter, et pourquoi, pour un chant d'assemblee.
    pistes: &'static [Piste],
}

#[derive(Clone, Copy)]
pub struct Piste {
    pub instrument: &'static str,
    pub raison: &'static str,
}

const FAMILLES: &[Famille] = &[
    Famille {
        nom: "guitare",
        // 134 cordes pincees, 135 guitare, 136 electrique, 138 acoustique,
        // 139 slide, 141 grattee, 142 banjo, 144 mandoline, 146 ukulele.
        classes: &[134, 135, 136, 138, 139, 141, 142, 144, 146],
        accompagnement: false,
        pistes: &[
            Piste {
                instrument: "piano",
                raison: "porte mieux quand l'assemblee est nombreuse : les accords tiennent le chant de bout en bout",
            },
            Piste {
                instrument: "saxophone",
                raison: "beau sur un couplet instrumental ou une reprise du refrain, sans couvrir les voix",
            },
            Piste {
                instrument: "cordes",
                raison: "pour un chant lent ou une meditation : ca remplit sans rythmer",
            },
        ],
    },
    Famille {
        nom: "piano ou clavier",
        // 148 piano, 149 piano electrique, 153 synthe, 155 clavecin.
        // La classe 147 "Keyboard (musical)" est volontairement absente : dans
        // AudioSet c'est le parent de l'orgue, donc elle s'allume sur un morceau
        // d'orgue et empechait alors de suggerer le piano.
        classes: &[148, 149, 153, 155],
        accompagnement: false,
        pistes: &[
            Piste {
                instrument: "guitare acoustique",
                raison: "plus intime : convient a un petit groupe ou a une veillee",
            },
            Piste {
                instrument: "orgue",
                raison: "pour un cantique traditionnel, et tres juste a Noel",
            },
            Piste {
                instrument: "cordes",
                raison: "donne de la hauteur a un chant d'adoration sans ajouter de rythme",
            },
        ],
    },
    Famille {
        nom: "orgue",
        // 150 orgue, 151 orgue electronique, 152 Hammond.
        classes: &[150, 151, 152],
        accompagnement: false,
        pistes: &[
            Piste {
                instrument: "piano",
                raison: "plus souple sur un tempo moderne, et plus facile a suivre pour les jeunes",
            },
            Piste {
                instrument: "cuivres",
                raison: "trompette et trombone sur un cantique de Noel : l'effet est immediat",
            },
            Piste {
                instrument: "guitare",
                raison: "pour rapprocher le chant d'une assemblee qui connait mal l'orgue",
            },
        ],
    },
    Famille {
        nom: "cordes",
        // 179 orchestre, 184 cordes frottees, 185 section de cordes,
        // 186 violon, 188 violoncelle, 194 harpe.
        classes: &[179, 184, 185, 186, 188, 194],
        accompagnement: false,
        pistes: &[
            Piste {
                instrument: "piano",
                raison: "donne un appui clair : les cordes seules laissent souvent l'assemblee sans repere",
            },
            Piste {
                instrument: "flute",
                raison: "porte la melodie en haut, utile si personne ne connait encore le chant",
            },
            Piste {
                instrument: "guitare",
                raison: "pour une version plus simple a repeter en semaine",
            },
        ],
    },
    Famille {
        nom: "cuivres",
        // 180 cuivres, 181 cor, 182 trompette, 183 trombone.
        classes: &[180, 181, 182, 183],
        accompagnement: false,
        pistes: &[
            Piste {
                instrument: "orgue",
                raison: "le couple orgue et cuivres est la couleur de Noel par excellence",
            },
            Piste {
                instrument: "piano",
                raison: "pour une version de semaine, plus facile a accompagner",
            },
            Piste {
                instrument: "saxophone",
                raison: "meme role que la trompette, mais plus doux sur les refrains repetes",
            },
        ],
    },
    Famille {
        nom: "saxophone, clarinette ou flute",
        // 190 vents, 191 flute, 192 saxophone, 193 clarinette.
        classes: &[190, 191, 192, 193],
        accompagnement: false,
        pistes: &[
            Piste {
                instrument: "trompette",
                raison: "plus eclatant pour une entree ou une fin de fete",
            },
            Piste {
                instrument: "piano",
                raison: "un vent seul ne donne pas les accords : le piano comble ce manque",
            },
            Piste {
                instrument: "cordes",
                raison: "pour un chant lent, si le vent sonne trop en avant",
            },
        ],
    },
    Famille {
        nom: "accordeon ou harmonica",
        classes: &[203, 204, 205],
        accompagnement: false,
        pistes: &[
            Piste {
                instrument: "piano",
                raison: "meme role d'accords, mais plus neutre",
            },
            Piste {
                instrument: "guitare",
                raison: "garde le cote populaire sans le timbre nasillard",
            },
        ],
    },
    Famille {
        nom: "percussions melodiques",
        // 173 cloches tubulaires, 174 percussions a maillets, 175 marimba,
        // 176 glockenspiel, 177 vibraphone, 178 steelpan.
        classes: &[173, 174, 175, 176, 177, 178],
        accompagnement: false,
        pistes: &[
            Piste {
                instrument: "piano",
                raison: "tient mieux la duree : les maillets s'eteignent vite",
            },
            Piste {
                instrument: "cordes",
                raison: "pour relier les notes au lieu de les detacher",
            },
        ],
    },
    // Ce qui suit accompagne presque toujours : on le signale sans proposer de
    // le remplacer.
    Famille {
        nom: "batterie",
        classes: &[156, 157, 158, 159, 160, 163, 166, 167],
        accompagnement: true,
        pistes: &[],
    },
    Famille {
        nom: "basse",
        classes: &[137, 189],
        accompagnement: true,
        pistes: &[],
    },
    Famille {
        nom: "choeur",
        classes: &[25],
        accompagnement: true,
        pistes: &[],
    },
];

/// Centile retenu pour juger la presence d'un instrument : on regarde les
/// meilleures trames, pas la moyenne. Un instrument qui s'entend franchement
/// pendant un dixieme de la chanson compte autant qu'un instrument present
/// partout en arriere-plan.
const CENTILE: f32 = 0.90;

/// En dessous de ce score au centile choisi, on considere que l'instrument
/// n'est pas la. Cale sur des mesures reelles : voir le README.
pub const SEUIL: f32 = 0.08;

/// Centile d'une suite de scores. Modifie la suite (tri en place).
fn centile(suite: &mut [f32], part: f32) -> f32 {
    if suite.is_empty() {
        return 0.0;
    }
    suite.sort_by(f32::total_cmp);
    let rang = ((suite.len() - 1) as f32 * part.clamp(0.0, 1.0)).round() as usize;
    suite[rang]
}

pub struct Detection {
    /// Familles entendues, de la plus marquee a la moins marquee.
    pub familles: Vec<(String, f32)>,
    /// Les dix classes YAMNet les mieux notees, tous sons confondus.
    /// On les expose pour que le resultat reste verifiable.
    pub classes_fortes: Vec<(usize, f32)>,
    pub nb_trames: usize,
}

impl Detection {
    /// La famille a remplacer : la mieux notee qui ne soit pas un accompagnement.
    pub fn principale(&self) -> Option<(&str, f32)> {
        self.familles
            .iter()
            .find(|(nom, _)| {
                FAMILLES
                    .iter()
                    .any(|f| f.nom == nom.as_str() && !f.accompagnement)
            })
            .map(|(nom, score)| (nom.as_str(), *score))
    }

    /// Suggestions pour la famille principale, en retirant ce qui est deja la.
    pub fn recommandations(&self) -> Vec<Piste> {
        let Some((principale, _)) = self.principale() else {
            return Vec::new();
        };
        let Some(famille) = FAMILLES.iter().find(|f| f.nom == principale) else {
            return Vec::new();
        };
        famille
            .pistes
            .iter()
            .copied()
            .filter(|piste| !self.deja_present(piste.instrument))
            .collect()
    }

    /// Ne propose pas un saxophone quand il y en a deja un.
    fn deja_present(&self, instrument: &str) -> bool {
        self.familles.iter().any(|(nom, score)| {
            *score >= SEUIL && nom_recouvre(nom, instrument)
        })
    }
}

/// Fait le lien entre le nom d'une suggestion et celui d'une famille.
fn nom_recouvre(famille: &str, instrument: &str) -> bool {
    let racine = |mot: &str| -> String {
        mot.chars()
            .take_while(|c| c.is_alphabetic())
            .collect::<String>()
            .to_lowercase()
    };
    let cible = racine(instrument);
    if cible.is_empty() {
        return false;
    }
    famille.split([' ', ',']).any(|mot| {
        let mot = racine(mot);
        !mot.is_empty() && (mot.starts_with(&cible) || cible.starts_with(&mot))
    })
}

pub fn detecter(
    audio: &Audio,
    chemin_modele: &Path,
    avancement: &dyn Fn(f32),
    interrompu: &dyn Fn() -> bool,
) -> Result<Detection> {
    let mono = en_mono_16k(audio);
    if mono.len() < TAUX_YAMNET as usize {
        return Err(anyhow!("moins d'une seconde de son : trop court pour juger"));
    }

    // ONNX Runtime n'accepte qu'UN environnement par processus, et sa garde est
    // definitive : une fois cree, tout autre appel a init() echoue, meme apres
    // liberation du premier. Comme la separation ouvre aussi une session dans ce
    // meme processus, on passe par l'environnement partage du projet.
    let environnement = crate::moteur::onnx::environnement()?;
    let constructeur = Session::builder(environnement)
        .map_err(|e| anyhow!("preparation du reseau : {e}"))?;
    let constructeur = constructeur
        .with_optimization_level(GraphOptimizationLevel::Level3)
        .map_err(|e| anyhow!("preparation du reseau : {e}"))?;
    let mut constructeur = constructeur;
    let mut session = constructeur
        .commit_from_file(chemin_modele)
        .map_err(|e| anyhow!("chargement de {} : {e}", chemin_modele.display()))?;
    let nom_entree = session
        .inputs()
        .first()
        .map(|e| e.name().to_string())
        .unwrap_or_else(|| "waveform".into());

    // Score de chaque classe, trame par trame. On garde tout parce que la
    // moyenne ne convient pas : dans un arrangement de groupe, chaque
    // instrument n'occupe qu'une part du spectre a chaque instant, donc toutes
    // les moyennes s'ecrasent. Ce qu'on veut savoir est : cet instrument
    // s'entend-il clairement a un moment ? C'est un haut centile qui le dit.
    let mut par_trame: Vec<Vec<f32>> = Vec::new();
    let mut nb_trames = 0usize;

    let nb_blocs = mono.len().div_ceil(BLOC);
    for (rang, morceau) in mono.chunks(BLOC).enumerate() {
        if interrompu() {
            return Err(anyhow!("interrompu"));
        }
        // Un morceau plus court que la fenetre du reseau ne donne aucune trame.
        if morceau.len() < TAUX_YAMNET as usize {
            continue;
        }
        let entree = Tensor::from_array((vec![morceau.len() as i64], morceau.to_vec()))
            .map_err(|e| anyhow!("preparation du son : {e}"))?;
        let sorties = session
            .run(ort::inputs![nom_entree.as_str() => entree])
            .map_err(|e| anyhow!("reconnaissance : {e}"))?;
        let (forme, valeurs) = sorties[0]
            .try_extract_tensor::<f32>()
            .map_err(|e| anyhow!("lecture du resultat : {e}"))?;

        // Forme attendue : [trames, 521].
        let classes = *forme.last().unwrap_or(&521) as usize;
        if classes == 0 {
            continue;
        }
        let trames = valeurs.len() / classes;
        for t in 0..trames {
            let debut = t * classes;
            let mut ligne = vec![0.0f32; 521];
            for c in 0..classes.min(521) {
                ligne[c] = valeurs[debut + c];
            }
            par_trame.push(ligne);
        }
        nb_trames += trames;
        avancement((rang + 1) as f32 / nb_blocs as f32);
    }

    if nb_trames == 0 {
        return Err(anyhow!("le reseau n'a rien pu analyser"));
    }

    // Pour chaque famille : son score trame par trame, puis le centile.
    let mut familles: Vec<(String, f32)> = FAMILLES
        .iter()
        .map(|famille| {
            let mut suite: Vec<f32> = par_trame
                .iter()
                .map(|ligne| {
                    // Le maximum des classes de la famille, et non leur somme :
                    // sinon une famille gagne juste parce qu'elle en compte plus.
                    famille
                        .classes
                        .iter()
                        .map(|c| ligne.get(*c).copied().unwrap_or(0.0))
                        .fold(0.0f32, f32::max)
                })
                .collect();
            (famille.nom.to_string(), centile(&mut suite, CENTILE))
        })
        .filter(|(_, score)| *score >= SEUIL)
        .collect();
    familles.sort_by(|a, b| b.1.total_cmp(&a.1));

    // Meme mesure pour la liste brute, pour que les chiffres se comparent.
    let mut classes_fortes: Vec<(usize, f32)> = (0..521)
        .map(|c| {
            let mut suite: Vec<f32> = par_trame.iter().map(|ligne| ligne[c]).collect();
            (c, centile(&mut suite, CENTILE))
        })
        .collect();
    classes_fortes.sort_by(|a, b| b.1.total_cmp(&a.1));
    classes_fortes.truncate(10);

    Ok(Detection { familles, classes_fortes, nb_trames })
}

/// Telecharge le modele au besoin, puis analyse.
pub fn analyser(
    audio: &Audio,
    avancement_telechargement: &dyn Fn(f32),
    avancement: &dyn Fn(f32),
    interrompu: &dyn Fn() -> bool,
) -> Result<Detection> {
    let chemin = modele::installer(&MODELE, avancement_telechargement)?;
    detecter(audio, &chemin, avancement, interrompu)
}

pub fn modele_installe() -> bool {
    modele::est_installe(&MODELE)
}

fn en_mono_16k(audio: &Audio) -> Vec<f32> {
    let reduit = audio::reechantillonner(audio, TAUX_YAMNET);
    let longueur = reduit.canaux.iter().map(|c| c.len()).max().unwrap_or(0);
    let nb = reduit.canaux.len().max(1) as f32;
    (0..longueur)
        .map(|i| {
            reduit
                .canaux
                .iter()
                .map(|c| c.get(i).copied().unwrap_or(0.0))
                .sum::<f32>()
                / nb
        })
        .collect()
}

// --- Affichage commun : la page Separer et l'onglet Arranger montrent la meme
// chose, donc le panneau vit ici, a cote des donnees qu'il decrit. ---

pub fn panneau(ui: &mut egui::Ui, titre: &str, detection: &Detection) {
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(egui::RichText::new(titre).strong());
        ui.add_space(4.0);

        if detection.familles.is_empty() {
            ui.label("Aucun instrument reconnu avec assez de certitude.");
            ui.label(
                egui::RichText::new(
                    "Il faut une dizaine de secondes de musique jouee : sur un accord tenu, le modele se trompe.",
                )
                .weak()
                .small(),
            );
        } else {
            for (nom, score) in &detection.familles {
                ui.horizontal(|ui| {
                    ui.add_sized([210.0, 18.0], egui::Label::new(nom.as_str()).truncate());
                    // Un score de 0,5 remplit la barre : au-dela, c'est franc.
                    ui.add(
                        egui::ProgressBar::new((score / 0.5).min(1.0))
                            .desired_width(160.0)
                            .text(format!("{score:.2}")),
                    );
                });
            }
        }

        let pistes = detection.recommandations();
        if !pistes.is_empty() {
            ui.add_space(8.0);
            ui.label(egui::RichText::new("A essayer dans une autre version").strong());
            ui.add_space(2.0);
            for piste in pistes {
                ui.label(format!("\u{2022} {} \u{2014} {}", piste.instrument, piste.raison));
            }
        } else if detection.principale().is_some() {
            ui.add_space(8.0);
            ui.label("Les autres couleurs sont deja presentes : rien de neuf a proposer.");
        }

        ui.add_space(8.0);
        ui.label(
            egui::RichText::new(
                "hira-masina ne sait pas rejouer la chanson sur un autre instrument : cela demande un export MIDI puis une retouche dans un logiciel audio.",
            )
            .weak()
            .small(),
        );
        ui.collapsing("Les dix sons les mieux notes", |ui| {
            for (indice, score) in &detection.classes_fortes {
                ui.label(
                    egui::RichText::new(format!("{score:.3}  {}", nom_classe(*indice)))
                        .weak()
                        .small(),
                );
            }
        });
    });
}

// --- Mode terminal : hira-masina --instruments playback.mp3 ---

pub fn rapport_terminal(chemin: &Path) -> Result<()> {
    let piste = audio::lire(chemin)?;
    println!(
        "{} : {:.0} s",
        chemin.display(),
        piste.duree_secondes()
    );
    if !modele_installe() {
        println!("Telechargement du modele {} (16 Mo, une seule fois)", MODELE.nom);
    }

    // Un compteur par etape : chaque fermeture garde le sien.
    fn afficher(etiquette: &str, dernier: &std::cell::Cell<u32>, fraction: f32) {
        let pourcent = (fraction * 100.0).round() as u32;
        if pourcent != dernier.get() {
            dernier.set(pourcent);
            print!("\r{etiquette} : {pourcent:>3} %");
            use std::io::Write;
            let _ = std::io::stdout().flush();
        }
    }
    let compteur_telechargement = std::cell::Cell::new(u32::MAX);
    let compteur_analyse = std::cell::Cell::new(u32::MAX);
    let detection = analyser(
        &piste,
        &|f| afficher("telechargement", &compteur_telechargement, f),
        &|f| afficher("analyse", &compteur_analyse, f),
        &|| false,
    )?;
    println!("\r{:40}", "");

    println!("Analyse sur {} tranches de 0,48 s.\n", detection.nb_trames);

    if detection.familles.is_empty() {
        println!("Aucun instrument reconnu au-dessus de {SEUIL:.2}.");
    } else {
        println!("Instruments entendus :");
        for (nom, score) in &detection.familles {
            let barre = "#".repeat(((score / 0.5).min(1.0) * 20.0).round() as usize);
            println!("  {nom:34} {score:.3}  {barre}");
        }
    }

    match detection.principale() {
        Some((principale, score)) => {
            println!("\nL'instrument qui mene : {principale} ({score:.3})");
            let pistes = detection.recommandations();
            if pistes.is_empty() {
                println!("Rien de nouveau a proposer : les autres couleurs sont deja la.");
            } else {
                println!("\nA essayer dans une autre version :");
                for piste in pistes {
                    println!("  {} \u{2014} {}", piste.instrument, piste.raison);
                }
            }
        }
        None => println!("\nPas d'instrument principal identifie : ecoutez vous-meme."),
    }

    println!("\nLes dix sons les mieux notes, pour verifier :");
    for (indice, score) in &detection.classes_fortes {
        println!("  {score:.3}  {}", nom_classe(*indice));
    }
    println!(
        "\nhira-masina ne sait pas rejouer la chanson sur un autre instrument :\n         cela demande un export MIDI puis une retouche dans GarageBand ou Reaper."
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn la_table_des_classes_se_lit() {
        assert_eq!(nom_classe(148), "Piano");
        assert_eq!(nom_classe(192), "Saxophone");
        assert_eq!(nom_classe(138), "Acoustic guitar");
        assert_eq!(nom_classe(150), "Organ");
        // Une classe dont le nom contient une virgule et des guillemets.
        assert!(nom_classe(186).starts_with("Violin"));
        assert_eq!(nom_classe(9999), "?");
    }

    #[test]
    fn le_centile_prend_les_meilleures_trames() {
        // Un instrument qui s'entend franchement sur un cinquieme de la chanson :
        // la moyenne vaut 0,10, le centile 90 doit rendre le niveau entendu.
        let mut suite: Vec<f32> = vec![0.0; 80];
        suite.extend(std::iter::repeat_n(0.5, 20));
        assert!(
            centile(&mut suite.clone(), 0.90) > 0.4,
            "le centile doit voir un passage qui occupe un cinquieme du morceau"
        );
        // Et il reste insensible a une trame isolee : un dixieme pile tombe sur
        // la frontiere, donc un seul pic sur dix ne suffit pas.
        let mut rare: Vec<f32> = vec![0.0; 99];
        rare.push(0.9);
        assert_eq!(centile(&mut rare, 0.90), 0.0);

        assert_eq!(centile(&mut suite.clone(), 0.0), 0.0);
        assert_eq!(centile(&mut [], 0.9), 0.0);
        let mut une = [0.3];
        assert_eq!(centile(&mut une, 0.9), 0.3);
    }

    #[test]
    fn un_nom_de_famille_recouvre_la_suggestion() {
        assert!(nom_recouvre("saxophone, clarinette ou flute", "saxophone"));
        assert!(nom_recouvre("piano ou clavier", "piano"));
        assert!(nom_recouvre("guitare", "guitare acoustique"));
        assert!(nom_recouvre("cordes", "cordes"));
        assert!(!nom_recouvre("guitare", "piano"));
        assert!(!nom_recouvre("batterie", "cordes"));
    }

    #[test]
    fn la_famille_principale_ignore_laccompagnement() {
        let detection = Detection {
            familles: vec![
                ("batterie".into(), 0.4),
                ("basse".into(), 0.3),
                ("guitare".into(), 0.2),
            ],
            classes_fortes: Vec::new(),
            nb_trames: 10,
        };
        assert_eq!(detection.principale().map(|(n, _)| n), Some("guitare"));
    }

    #[test]
    fn on_ne_propose_pas_ce_qui_est_deja_la() {
        let detection = Detection {
            familles: vec![
                ("guitare".into(), 0.3),
                ("piano ou clavier".into(), 0.25),
            ],
            classes_fortes: Vec::new(),
            nb_trames: 10,
        };
        let noms: Vec<&str> = detection
            .recommandations()
            .iter()
            .map(|p| p.instrument)
            .collect();
        assert!(!noms.contains(&"piano"), "le piano est deja la : {noms:?}");
        assert!(noms.contains(&"saxophone"));
    }

    #[test]
    fn sans_rien_dentendu_il_ny_a_pas_de_suggestion() {
        let detection = Detection {
            familles: Vec::new(),
            classes_fortes: Vec::new(),
            nb_trames: 10,
        };
        assert!(detection.principale().is_none());
        assert!(detection.recommandations().is_empty());
    }

    /// Regression : sur un morceau d'orgue, la classe parente "Keyboard" ne doit
    /// pas faire croire qu'un piano joue, sinon on ne peut plus le suggerer.
    #[test]
    fn lorgue_nempeche_pas_de_suggerer_le_piano() {
        let piano = FAMILLES
            .iter()
            .find(|f| f.nom == "piano ou clavier")
            .expect("la famille du piano");
        assert!(
            !piano.classes.contains(&147),
            "la classe parente Keyboard ne doit pas compter pour le piano"
        );
        let detection = Detection {
            familles: vec![("orgue".into(), 0.43)],
            classes_fortes: Vec::new(),
            nb_trames: 100,
        };
        let noms: Vec<&str> = detection
            .recommandations()
            .iter()
            .map(|p| p.instrument)
            .collect();
        assert!(noms.contains(&"piano"), "suggestions : {noms:?}");
    }

    /// Regression : la separation et YAMNet tournent dans le meme processus.
    /// Si YAMNet creait son propre environnement ort, le second des deux a
    /// demarrer tomberait sur "only one environment is allowed per process".
    #[test]
    fn yamnet_partage_lenvironnement_de_la_separation() {
        if !modele_installe() {
            // Modele absent : rien a verifier ici, le test ne prouve rien.
            return;
        }
        // On cree d'abord l'environnement, comme le fait la separation.
        crate::moteur::onnx::environnement().expect("environnement partage");
        // YAMNet doit quand meme pouvoir ouvrir sa session.
        let silence = Audio {
            taux: TAUX_YAMNET,
            canaux: vec![vec![0.0; TAUX_YAMNET as usize * 2]; 2],
        };
        let detection = detecter(&silence, &modele::chemin(&MODELE), &|_| {}, &|| false)
            .expect("YAMNet doit charger apres la creation de l'environnement");
        assert!(detection.nb_trames > 0, "aucune trame analysee");
    }

    #[test]
    fn toutes_les_classes_sont_dans_les_bornes() {
        for famille in FAMILLES {
            for classe in famille.classes {
                assert!(*classe < 521, "{} : classe {classe} hors bornes", famille.nom);
            }
        }
    }
}
