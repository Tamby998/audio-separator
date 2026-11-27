// Des versions pretes a ecouter, faites a partir du playback.
//
// Chacune enchaine les memes briques : separation harmonique/percussif,
// tonalite, vitesse, timbre, fondus. Rien n'est rejoue sur un autre
// instrument : ce sont des arrangements du son existant.
use crate::arrangement;
use crate::audio::Audio;
use crate::etirement;
use crate::filtres;
use crate::percussions;
use anyhow::Result;

pub struct Version {
    pub nom: &'static str,
    /// A quoi elle sert, en une ligne.
    pub pour: &'static str,
    /// Niveau de la percussion. 1,0 n'y touche pas, 0,0 l'enleve, 2,0 la
    /// double. Des qu'on s'ecarte de 1,0, la separation est faite.
    pub percussion: f32,
    pub demi_tons: f32,
    pub vitesse: f32,
    pub grave_db: f32,
    pub aigu_db: f32,
    /// Fondu d'entree et de sortie, en secondes.
    pub fondu: f32,
}

pub const VERSIONS: &[Version] = &[
    Version {
        nom: "Acoustique",
        pour: "cymbales et charleston s'effacent, la caisse claire s'adoucit ; la grosse caisse reste",
        percussion: 0.0,
        demi_tons: 0.0,
        vitesse: 1.0,
        grave_db: 0.0,
        aigu_db: -4.0,
        fondu: 0.0,
    },
    Version {
        nom: "Douce (adoration)",
        pour: "deux demi-tons plus bas, nettement plus lente et plus ronde, entree en fondu",
        percussion: 0.15,
        demi_tons: -2.0,
        vitesse: 0.92,
        grave_db: 2.5,
        aigu_db: -8.0,
        fondu: 4.0,
    },
    Version {
        nom: "Pour l'assemblee",
        pour: "trois demi-tons plus bas, meme tempo : meme les voix graves suivent",
        percussion: 1.0,
        demi_tons: -3.0,
        vitesse: 1.0,
        grave_db: 1.0,
        aigu_db: -1.0,
        fondu: 0.0,
    },
    Version {
        nom: "Entrainante",
        pour: "un ton plus haut, plus rapide, grave et aigu rehausses",
        percussion: 1.0,
        demi_tons: 2.0,
        vitesse: 1.08,
        grave_db: 4.0,
        aigu_db: 5.0,
        fondu: 0.0,
    },
    Version {
        nom: "Rythmee (ambiance)",
        pour: "nettement plus rapide, batterie triplee : entree, sortie, moment de fete",
        percussion: 3.0,
        demi_tons: 0.0,
        // 12 % : en dessous de 8 % l'oreille ne compte pas cela comme un
        // changement de tempo, elle croit juste que c'est le meme morceau.
        vitesse: 1.12,
        grave_db: 5.0,
        aigu_db: 3.0,
        fondu: 0.0,
    },
    Version {
        nom: "Pour repeter",
        pour: "nettement plus lente, sans changer la tonalite : pour apprendre",
        percussion: 1.0,
        demi_tons: 0.0,
        vitesse: 0.72,
        grave_db: -2.0,
        aigu_db: 3.0,
        fondu: 0.0,
    },
    Version {
        nom: "Fond sonore",
        pour: "feutree, aigus et cymbales effaces : passe sous une priere ou une lecture",
        percussion: 0.0,
        demi_tons: 0.0,
        vitesse: 1.0,
        grave_db: -3.0,
        aigu_db: -14.0,
        fondu: 2.0,
    },
];

impl Version {
    /// Ce que la version change, en chiffres. Sans cela, rien a l'ecran ne
    /// distingue deux boutons l'un de l'autre.
    pub fn resume(&self) -> String {
        let mut bouts: Vec<String> = Vec::new();
        if self.demi_tons.abs() > 0.01 {
            bouts.push(format!("{:+.0} demi-tons", self.demi_tons));
        }
        if (self.vitesse - 1.0).abs() > 0.005 {
            let ecart = (self.vitesse - 1.0) * 100.0;
            bouts.push(format!(
                "{:.0} % plus {}",
                ecart.abs(),
                if ecart < 0.0 { "lent" } else { "rapide" }
            ));
        }
        if self.percussion >= 1.8 {
            bouts.push("batterie doublee".into());
        } else if self.percussion >= 1.1 {
            bouts.push("batterie en avant".into());
        } else if self.percussion <= 0.05 {
            bouts.push("sans cymbales".into());
        } else if self.percussion <= 0.9 {
            bouts.push("cymbales attenuees".into());
        }
        // Gradue, sinon deux versions tres differentes s'affichent pareil.
        if self.aigu_db <= -10.0 {
            bouts.push("aigus tres effaces".into());
        } else if self.aigu_db <= -3.0 {
            bouts.push("aigus adoucis".into());
        } else if self.aigu_db >= 3.0 {
            bouts.push("aigus rehausses".into());
        }
        if self.grave_db >= 2.0 {
            bouts.push("grave plus plein".into());
        } else if self.grave_db <= -2.0 {
            bouts.push("grave allege".into());
        }
        if bouts.is_empty() {
            "sans changement".into()
        } else {
            bouts.join(" \u{00b7} ")
        }
    }
}

/// Nom de fichier court, sans accent ni espace.
pub fn etiquette(version: &Version) -> String {
    version
        .nom
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .trim_matches('-')
        .replace("--", "-")
}

/// Retrouve une version par son nom, ecrit comme on veut.
pub fn par_nom(texte: &str) -> Option<&'static Version> {
    let cherche: String = texte
        .to_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();
    if cherche.is_empty() {
        return None;
    }
    VERSIONS.iter().find(|v| {
        let nom: String = etiquette(v).chars().filter(|c| c.is_ascii_alphanumeric()).collect();
        // contains et non starts_with : « assemblee » doit retrouver « pour-l-assemblee ».
        nom.contains(&cherche)
    })
}

/// Fabrique la version demandee. `avancement` recoit une fraction entre 0 et 1.
pub fn produire(
    audio: &Audio,
    version: &Version,
    avancement: &dyn Fn(f32),
    interrompu: &dyn Fn() -> bool,
) -> Result<Audio> {
    // 1. Regler le niveau de la percussion. C'est l'etape longue.
    let mut piste = if (version.percussion - 1.0).abs() > 0.01 {
        // Force maximale : on tranche net, puis on dose au remontage.
        let (harmonique, percussif) =
            percussions::separer(audio, 1.0, &|f| avancement(f * 0.7), interrompu)?;
        melanger(&harmonique, &percussif, version.percussion)
    } else {
        audio.clone()
    };
    if interrompu() {
        return Err(anyhow::anyhow!("interrompu"));
    }
    avancement(0.7);

    // 2. Tonalite et vitesse.
    if version.demi_tons.abs() > 0.01 || (version.vitesse - 1.0).abs() > 0.005 {
        piste = etirement::transformer(&piste, version.vitesse, version.demi_tons)?;
    }
    avancement(0.9);

    // 3. Timbre.
    filtres::egaliser(&mut piste, version.grave_db, version.aigu_db);
    avancement(0.95);

    // 4. Fondus.
    if version.fondu > 0.0 {
        let duree = arrangement::en_echantillons(version.fondu, piste.taux.max(1));
        arrangement::fondu_entree(&mut piste, duree);
        arrangement::fondu_sortie(&mut piste, duree);
    }
    avancement(1.0);
    Ok(piste)
}

/// Remonte les deux moities, la percussion a un niveau choisi.
///
/// On ne tronque pas a 1,0 : renforcer la batterie depasserait alors la limite
/// a chaque coup et grésillerait. On baisse le tout juste ce qu'il faut.
fn melanger(harmonique: &Audio, percussif: &Audio, niveau: f32) -> Audio {
    let nb = harmonique.canaux.len().max(percussif.canaux.len());
    let mut canaux: Vec<Vec<f32>> = (0..nb)
        .map(|c| {
            let h = harmonique.canaux.get(c).map(|v| v.as_slice()).unwrap_or(&[]);
            let p = percussif.canaux.get(c).map(|v| v.as_slice()).unwrap_or(&[]);
            let longueur = h.len().max(p.len());
            (0..longueur)
                .map(|i| {
                    h.get(i).copied().unwrap_or(0.0) + p.get(i).copied().unwrap_or(0.0) * niveau
                })
                .collect()
        })
        .collect();

    let crete = canaux
        .iter()
        .flat_map(|c| c.iter())
        .fold(0.0f32, |m, v| m.max(v.abs()));
    if crete > 0.99 {
        let reduction = 0.99 / crete;
        for canal in &mut canaux {
            for valeur in canal.iter_mut() {
                *valeur *= reduction;
            }
        }
    }
    Audio { taux: harmonique.taux, canaux }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Un accord tenu discret plus des coups francs : le coup doit nettement
    /// ressortir dans l'original, sinon la mesure n'a pas de marge.
    fn bruit(taux: u32, duree: f32) -> Audio {
        let n = (taux as f32 * duree) as usize;
        let mut canal = vec![0.0f32; n];
        for (i, v) in canal.iter_mut().enumerate() {
            let t = i as f32 / taux as f32;
            *v = 0.10
                * ((std::f32::consts::TAU * 220.0 * t).sin()
                    + (std::f32::consts::TAU * 330.0 * t).sin());
        }
        let mut i = taux as usize / 2;
        while i < n {
            for k in 0..160 {
                if i + k < n {
                    let decroissance = 1.0 - k as f32 / 160.0;
                    canal[i + k] += 0.7 * decroissance * if k % 2 == 0 { 1.0 } else { -1.0 };
                }
            }
            i += taux as usize / 2;
        }
        Audio { taux, canaux: vec![canal.clone(), canal] }
    }

    #[test]
    fn chaque_version_sort_une_piste_utilisable() {
        let source = bruit(44_100, 3.0);
        for version in VERSIONS {
            let sortie = produire(&source, version, &|_| {}, &|| false)
                .unwrap_or_else(|e| panic!("{} : {e:#}", version.nom));
            assert_eq!(sortie.canaux.len(), 2, "{} : canaux perdus", version.nom);
            let n = sortie.canaux[0].len();
            // La duree suit la vitesse demandee.
            let attendu = (source.canaux[0].len() as f32 / version.vitesse) as usize;
            let ecart = (n as f32 - attendu as f32).abs() / attendu as f32;
            assert!(ecart < 0.05, "{} : duree {n} au lieu de {attendu}", version.nom);
            // Et il reste du son.
            let crete = sortie.canaux[0].iter().fold(0.0f32, |m, v| m.max(v.abs()));
            assert!(crete > 0.01, "{} : piste muette", version.nom);
            assert!(crete <= 1.0001, "{} : piste saturee ({crete})", version.nom);
        }
    }

    #[test]
    fn la_version_acoustique_baisse_vraiment_la_percussion() {
        let source = bruit(44_100, 3.0);
        let acoustique = VERSIONS.iter().find(|v| v.nom == "Acoustique").unwrap();
        let sortie = produire(&source, acoustique, &|_| {}, &|| false).expect("version");

        // Ce qui compte n'est pas le niveau absolu au moment du clic : l'accord
        // tenu y joue aussi et domine la fenetre. Ce qui compte est de combien le
        // clic RESSORT du reste. Ce relief doit diminuer.
        let niveau = |x: &[f32]| -> f32 {
            let e: f64 = x.iter().map(|v| (*v as f64) * (*v as f64)).sum();
            10.0 * ((e / x.len() as f64) + 1e-20).log10() as f32
        };
        let clic = 22_050;
        let calme = clic + 8_000;
        let relief = |piste: &[f32]| -> f32 {
            niveau(&piste[clic..clic + 256]) - niveau(&piste[calme..calme + 256])
        };
        let avant = relief(&source.canaux[0]);
        let apres = relief(&sortie.canaux[0]);
        assert!(
            avant > 8.0,
            "le signal d'essai est mal dose : le coup ne ressort que de {avant:.1} dB"
        );
        assert!(
            apres < avant - 5.0,
            "relief du coup : {apres:.1} dB apres contre {avant:.1} dB avant"
        );
    }

    /// Deux versions doivent se distinguer d'un coup d'oeil, sinon l'utilisateur
    /// ne sait pas laquelle choisir.
    /// L'inverse de l'acoustique : le coup doit ressortir davantage.
    #[test]
    fn la_version_rythmee_met_la_batterie_en_avant() {
        let source = bruit(44_100, 3.0);
        let rythmee = VERSIONS.iter().find(|v| v.nom.starts_with("Rythmee")).unwrap();
        let sortie = produire(&source, rythmee, &|_| {}, &|| false).expect("version");
        let niveau = |x: &[f32]| -> f32 {
            let e: f64 = x.iter().map(|v| (*v as f64) * (*v as f64)).sum();
            10.0 * ((e / x.len() as f64) + 1e-20).log10() as f32
        };
        // La version rythmee est un peu plus rapide : on cherche le coup au bon
        // endroit, c'est-a-dire plus tot.
        let clic_source = 22_050;
        let clic_sortie = (clic_source as f32 * rythmee.vitesse.recip()) as usize;
        let relief = |piste: &[f32], clic: usize| -> f32 {
            niveau(&piste[clic..clic + 256]) - niveau(&piste[clic + 8_000..clic + 8_256])
        };
        let avant = relief(&source.canaux[0], clic_source);
        let apres = relief(&sortie.canaux[0], clic_sortie);
        assert!(
            apres > avant + 2.0,
            "relief du coup : {apres:.1} dB apres contre {avant:.1} dB avant"
        );
    }

    /// Un changement de vitesse sous 8 % ne s'entend pas : autant ne pas
    /// l'annoncer. Ce test m'a ete dicte par l'utilisateur, qui ne percevait
    /// aucune difference sur une version annoncee « rythmee » a +4 %.
    #[test]
    fn un_changement_de_vitesse_annonce_doit_sentendre() {
        for version in VERSIONS {
            let ecart = (version.vitesse - 1.0).abs();
            assert!(
                ecart < 0.005 || ecart >= 0.079,
                "{} : {:.0} % de vitesse, c'est trop peu pour s'entendre",
                version.nom,
                ecart * 100.0
            );
        }
    }

    #[test]
    fn chaque_version_a_un_resume_distinct() {
        let resumes: Vec<String> = VERSIONS.iter().map(|v| v.resume()).collect();
        for (i, r) in resumes.iter().enumerate() {
            assert!(!r.is_empty(), "{} : resume vide", VERSIONS[i].nom);
            assert_ne!(r, "sans changement", "{} : ne change rien", VERSIONS[i].nom);
        }
        let mut tries = resumes.clone();
        tries.sort();
        tries.dedup();
        assert_eq!(tries.len(), resumes.len(), "deux versions ont le meme resume");
    }

    #[test]
    fn on_retrouve_une_version_par_son_nom() {
        assert_eq!(par_nom("acoustique").map(|v| v.nom), Some("Acoustique"));
        assert_eq!(par_nom("ACOUSTIQUE").map(|v| v.nom), Some("Acoustique"));
        assert_eq!(par_nom("douce").map(|v| v.nom), Some("Douce (adoration)"));
        assert_eq!(par_nom("assemblee").map(|v| v.nom), Some("Pour l'assemblee"));
        assert!(par_nom("reggae").is_none());
        assert!(par_nom("").is_none());
    }

    #[test]
    fn les_etiquettes_font_des_noms_de_fichier() {
        assert_eq!(etiquette(&VERSIONS[0]), "acoustique");
        for version in VERSIONS {
            let e = etiquette(version);
            assert!(!e.is_empty());
            assert!(e.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'), "{e}");
        }
    }
}
