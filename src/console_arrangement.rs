// Mode terminal de l'arrangement : les memes operations que la fenetre, mais
// scriptables (utile pour preparer un medley, et pour verifier les calculs).
//
//   hira-masina --arranger playback.mp3 --section 72 98 --fois 3
//   hira-masina --arranger playback.mp3 --demi-tons -1 --vitesse 0.95
//   hira-masina --arranger a.mp3 --coller b.mp3 --fondu-sortie 4
use crate::arrangement::{self, Segment};
use crate::audio;
use crate::etirement;
use crate::rejouer::{self, Instrument};
use crate::rythmique::{self, Motif};
use crate::tempo;
use crate::versions::{self, Version};
use anyhow::{anyhow, Context, Result};
use std::path::{Path, PathBuf};
use std::time::Instant;

#[derive(Default)]
pub struct Reglages {
    pub section: Option<(f32, f32)>,
    pub fois: usize,
    pub rogner: bool,
    pub silence: Option<(f32, f32)>,
    pub demi_tons: f32,
    pub vitesse: f32,
    pub fondu_entree: f32,
    pub fondu_sortie: f32,
    pub coller: Option<PathBuf>,
    pub accrocher: bool,
    pub version: Option<&'static Version>,
    pub rythme: Option<&'static Motif>,
    pub rejoue_sur: Option<&'static Instrument>,
    pub niveau_rythme: f32,
    pub sortie: Option<PathBuf>,
    pub wav: bool,
}

/// Lit les arguments de la ligne de commande. Rend None si --arranger est absent.
pub fn depuis_arguments(bruts: &[String]) -> Option<(PathBuf, Reglages)> {
    let position = bruts.iter().position(|a| a == "--arranger")?;
    let entree = PathBuf::from(bruts.get(position + 1)?);

    let valeur = |nom: &str| -> Option<&String> {
        bruts.iter().position(|a| a == nom).and_then(|i| bruts.get(i + 1))
    };
    let nombre = |nom: &str, defaut: f32| -> f32 {
        valeur(nom).and_then(|v| v.parse().ok()).unwrap_or(defaut)
    };

    let section = bruts.iter().position(|a| a == "--section").and_then(|i| {
        let debut = bruts.get(i + 1)?.parse().ok()?;
        let fin = bruts.get(i + 2)?.parse().ok()?;
        Some((debut, fin))
    });
    let silence = bruts.iter().position(|a| a == "--silence").and_then(|i| {
        let position = bruts.get(i + 1)?.parse().ok()?;
        let duree = bruts.get(i + 2)?.parse().ok()?;
        Some((position, duree))
    });

    Some((
        entree,
        Reglages {
            section,
            fois: nombre("--fois", 1.0).round().max(1.0) as usize,
            rogner: bruts.iter().any(|a| a == "--rogner"),
            silence,
            demi_tons: nombre("--demi-tons", 0.0),
            vitesse: nombre("--vitesse", 1.0),
            fondu_entree: nombre("--fondu-entree", 0.0),
            fondu_sortie: nombre("--fondu-sortie", 0.0),
            coller: valeur("--coller").map(PathBuf::from),
            accrocher: !bruts.iter().any(|a| a == "--libre"),
            version: valeur("--version").and_then(|v| versions::par_nom(v)),
            rythme: valeur("--rythme").and_then(|v| rythmique::par_nom(v)),
            rejoue_sur: valeur("--rejoue-sur").and_then(|v| rejouer::par_nom(v)),
            niveau_rythme: nombre("--niveau", 0.6),
            sortie: valeur("--sortie").map(PathBuf::from),
            wav: bruts.iter().any(|a| a == "--wav"),
        },
    ))
}

pub fn executer(entree: &Path, reglages: &Reglages) -> Result<()> {
    let depart = Instant::now();
    let mut piste = audio::lire(entree)?;
    let taux = piste.taux.max(1);
    println!(
        "{} : {} , {} Hz",
        entree.display(),
        duree_lisible(piste.duree_secondes()),
        taux
    );

    let grille = tempo::analyser(&piste);
    match &grille {
        Some(g) => println!("tempo trouve : {:.0} bpm, {} mesures", g.bpm, g.mesures.len()),
        None => println!("tempo non trouve : les coupes resteront libres"),
    }

    // Accrochage des bornes sur les debuts de mesure.
    let section = reglages.section.map(|(debut, fin)| {
        let (debut, fin) = match (&grille, reglages.accrocher) {
            (Some(g), true) => {
                let tolerance = 30.0 / g.bpm;
                (
                    tempo::accrocher(debut, &g.mesures, tolerance),
                    tempo::accrocher(fin, &g.mesures, tolerance),
                )
            }
            _ => (debut, fin),
        };
        if reglages.section != Some((debut, fin)) {
            println!(
                "bornes accrochees : {:.3} s -> {:.3} s",
                debut, fin
            );
        }
        Segment {
            debut: arrangement::en_echantillons(debut, taux),
            fin: arrangement::en_echantillons(fin, taux),
        }
    });

    // La version d'abord : elle peut changer la vitesse, donc les reperes.
    if let Some(version) = reglages.version {
        println!("\nVersion « {} » : {}", version.nom, version.pour);
        let dernier = std::cell::Cell::new(u32::MAX);
        piste = versions::produire(
            &piste,
            version,
            &|fraction| {
                let pourcent = (fraction * 100.0).round() as u32;
                if pourcent != dernier.get() {
                    dernier.set(pourcent);
                    print!("\rfabrication : {pourcent:>3} %");
                    use std::io::Write;
                    let _ = std::io::stdout().flush();
                }
            },
            &|| false,
        )?;
        println!("\rfabriquee : {}          ", duree_lisible(piste.duree_secondes()));
    }

    let fondu = arrangement::en_echantillons(arrangement::FONDU_DEFAUT, taux);

    if let Some(section) = section {
        if reglages.rogner {
            piste = arrangement::rogner(&piste, section);
            println!("decoupe : {}", duree_lisible(piste.duree_secondes()));
        } else if reglages.fois > 1 {
            piste = arrangement::repeter(&piste, section, reglages.fois, fondu);
            println!(
                "partie repetee {} fois : {}",
                reglages.fois,
                duree_lisible(piste.duree_secondes())
            );
        }
    } else if reglages.fois > 1 {
        return Err(anyhow!("--fois demande aussi --section debut fin"));
    }

    if let Some((position, duree)) = reglages.silence {
        piste = arrangement::inserer_silence(
            &piste,
            arrangement::en_echantillons(position, taux),
            arrangement::en_echantillons(duree, taux),
        );
        println!("silence de {duree} s insere a {position} s");
    }

    if (reglages.vitesse - 1.0).abs() > 1e-4 || reglages.demi_tons.abs() > 1e-4 {
        piste = etirement::transformer(&piste, reglages.vitesse, reglages.demi_tons)?;
        println!(
            "vitesse {:.2}, tonalite {:+.0} demi-tons : {}",
            reglages.vitesse,
            reglages.demi_tons,
            duree_lisible(piste.duree_secondes())
        );
    }

    if let Some(autre) = &reglages.coller {
        let second = audio::lire(autre)?;
        piste = arrangement::coller(&piste, &second, arrangement::en_echantillons(1.0, taux));
        println!("colle avec {} : {}", autre.display(), duree_lisible(piste.duree_secondes()));
    }

    if reglages.fondu_entree > 0.0 {
        arrangement::fondu_entree(&mut piste, arrangement::en_echantillons(reglages.fondu_entree, taux));
    }
    if reglages.fondu_sortie > 0.0 {
        arrangement::fondu_sortie(&mut piste, arrangement::en_echantillons(reglages.fondu_sortie, taux));
    }

    // Rejouer sur un autre instrument : avant la rythmique, pour que celle-ci
    // se cale sur la piste telle qu'elle sera entendue.
    if let Some(instrument) = reglages.rejoue_sur {
        let banque = crate::moteur::modele::dossier_modeles().join("FluidR3_GM.sf2");
        if !banque.exists() {
            return Err(anyhow!("banque de sons absente : {}", banque.display()));
        }
        println!("\nRejoue sur « {} » : {}", instrument.nom, instrument.pour);
        let dernier = std::cell::Cell::new(u32::MAX);
        piste = crate::transcription::rejouer_sur(&piste, instrument, &banque, &|fraction| {
            let p = (fraction * 100.0).round() as u32;
            if p != dernier.get() {
                dernier.set(p);
                print!("\rtranscription puis synthese : {p:>3} %");
                use std::io::Write;
                let _ = std::io::stdout().flush();
            }
        })?;
        println!("\r  rejoue : {}                          ", duree_lisible(piste.duree_secondes()));
    }

    // La rythmique vient en dernier : elle se cale sur les temps de la piste
    // telle qu'elle sera entendue, apres tout changement de vitesse.
    if let Some(motif) = reglages.rythme {
        let banque = crate::moteur::modele::dossier_modeles().join("FluidR3_GM.sf2");
        if !banque.exists() {
            return Err(anyhow!(
                "banque de sons absente : attendue dans {}",
                banque.display()
            ));
        }
        let grille_finale = tempo::analyser(&piste)
            .ok_or_else(|| anyhow!("aucune pulsation lisible : rythmique impossible"))?;
        println!(
            "\nRythmique « {} » : {}",
            motif.nom, motif.pour
        );
        println!(
            "  posee sur {} temps a {:.0} bpm",
            grille_finale.temps.len(),
            grille_finale.bpm
        );
        let dernier = std::cell::Cell::new(u32::MAX);
        piste = rythmique::ajouter(
            &piste,
            &grille_finale,
            motif,
            &banque,
            reglages.niveau_rythme,
            &|fraction| {
                let p = (fraction * 100.0).round() as u32;
                if p != dernier.get() {
                    dernier.set(p);
                    print!("\rsynthese : {p:>3} %");
                    use std::io::Write;
                    let _ = std::io::stdout().flush();
                }
            },
        )?;
        println!("\r  rythmique ajoutee au niveau {:.2}      ", reglages.niveau_rythme);
    }

    let destination = destination(entree, reglages)?;
    if reglages.wav {
        audio::ecrire_wav(&destination, &piste)?;
    } else {
        audio::ecrire_mp3(&destination, &piste)?;
    }
    let taille = std::fs::metadata(&destination).map(|m| m.len()).unwrap_or(0);
    println!(
        "\nEcrit en {:.1} s : {} ({:.1} Mo, {})",
        depart.elapsed().as_secs_f32(),
        destination.display(),
        taille as f64 / 1e6,
        duree_lisible(piste.duree_secondes())
    );
    Ok(())
}

/// On n'ecrase jamais la source : on numerote a cote.
fn destination(entree: &Path, reglages: &Reglages) -> Result<PathBuf> {
    if let Some(demande) = &reglages.sortie {
        if let Some(parent) = demande.parent() {
            std::fs::create_dir_all(parent).ok();
        }
        return Ok(demande.clone());
    }
    let extension = if reglages.wav { "wav" } else { "mp3" };
    let mut tronc = entree
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .ok_or_else(|| anyhow!("nom de fichier illisible"))?;
    if let Some(version) = reglages.version {
        tronc = format!("{tronc}-{}", versions::etiquette(version));
    }
    if let Some(instrument) = reglages.rejoue_sur {
        tronc = format!("{tronc}-{}", instrument.nom.to_lowercase().replace(' ', "-"));
    }
    if let Some(motif) = reglages.rythme {
        tronc = format!("{tronc}-{}", motif.nom.to_lowercase());
    }
    let dossier = entree.parent().unwrap_or(Path::new("."));
    let mut numero = 1;
    loop {
        let essai = dossier.join(format!("{tronc}-arrange-{numero}.{extension}"));
        if !essai.exists() {
            return Ok(essai);
        }
        numero += 1;
        if numero > 999 {
            return Err(anyhow!("trop de fichiers deja arranges a cote de la source"))
                .context("choix du nom de sortie");
        }
    }
}

fn duree_lisible(secondes: f32) -> String {
    let total = secondes.max(0.0);
    format!("{}:{:05.2}", total as u32 / 60, total % 60.0)
}
