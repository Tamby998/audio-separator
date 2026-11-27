// Mode terminal : meme moteur que la fenetre, utile pour verifier et pour les lots.
use crate::moteur::paroles::Langue;
use crate::moteur::{self, Demande, Format, Progression};
use anyhow::Result;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

pub fn executer(
    entree: &Path,
    sortie: Option<&PathBuf>,
    paroles: bool,
    format: Format,
    langue: Langue,
    soigne: bool,
) -> Result<()> {
    let dossier_sortie = sortie
        .cloned()
        .unwrap_or_else(|| PathBuf::from("sorties"));
    let demande = Demande {
        entree: entree.to_path_buf(),
        dossier_sortie,
        paroles,
        langue,
        format,
        soigne,
    };

    let depart = Instant::now();
    // Mutex et atomique : le moteur partage ce rappel entre plusieurs fils.
    let derniere_etape = Mutex::new(String::new());
    let dernier_pourcent = AtomicU32::new(u32::MAX);
    let rapport: moteur::Rapport = Arc::new(move |message: Progression| match message {
        Progression::Etape(texte) => {
            let mut etape = derniere_etape.lock().unwrap();
            if !etape.is_empty() {
                println!();
            }
            print!("{texte}");
            let _ = std::io::stdout().flush();
            *etape = texte;
            dernier_pourcent.store(u32::MAX, Ordering::Relaxed);
        }
        Progression::Avancement(fraction) => {
            let pourcent = (fraction * 100.0).round() as u32;
            if pourcent != dernier_pourcent.swap(pourcent, Ordering::Relaxed) {
                print!("\r{} : {pourcent:>3} %", derniere_etape.lock().unwrap());
                let _ = std::io::stdout().flush();
            }
        }
        Progression::Arrete => println!("\nArrete."),
        Progression::Termine(_) | Progression::Erreur(_) => {}
    });

    let fichiers = moteur::executer(&demande, rapport, Arc::new(AtomicBool::new(false)))?;

    println!("\n\nTermine en {:.1} s.", depart.elapsed().as_secs_f32());
    for fichier in &fichiers {
        let taille = std::fs::metadata(fichier).map(|m| m.len()).unwrap_or(0);
        println!("  {} ({:.1} Mo)", fichier.display(), taille as f64 / 1e6);
    }
    Ok(())
}
