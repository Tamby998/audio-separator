// Mode terminal : meme moteur que la fenetre, utile pour verifier et pour les lots.
use crate::moteur::{self, Demande, Progression};
use anyhow::Result;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Instant;

pub fn executer(entree: &Path, sortie: Option<&PathBuf>) -> Result<()> {
    let dossier_sortie = sortie
        .cloned()
        .unwrap_or_else(|| PathBuf::from("sorties"));
    let demande = Demande { entree: entree.to_path_buf(), dossier_sortie };

    let depart = Instant::now();
    // RefCell : le moteur attend un Fn, pas un FnMut.
    let derniere_etape = std::cell::RefCell::new(String::new());
    let dernier_pourcent = std::cell::Cell::new(u32::MAX);
    let rapport = |message: Progression| match message {
        Progression::Etape(texte) => {
            if !derniere_etape.borrow().is_empty() {
                println!();
            }
            print!("{texte}");
            let _ = std::io::stdout().flush();
            *derniere_etape.borrow_mut() = texte;
            dernier_pourcent.set(u32::MAX);
        }
        Progression::Avancement(fraction) => {
            let pourcent = (fraction * 100.0).round() as u32;
            if pourcent != dernier_pourcent.get() {
                dernier_pourcent.set(pourcent);
                print!("\r{} : {pourcent:>3} %", derniere_etape.borrow());
                let _ = std::io::stdout().flush();
            }
        }
        Progression::Termine(_) | Progression::Erreur(_) => {}
    };

    let fichiers = moteur::executer(&demande, &rapport, &|| false)?;

    println!("\n\nTermine en {:.1} s.", depart.elapsed().as_secs_f32());
    for fichier in &fichiers {
        let taille = std::fs::metadata(fichier).map(|m| m.len()).unwrap_or(0);
        println!("  {} ({:.1} Mo)", fichier.display(), taille as f64 / 1e6);
    }
    Ok(())
}
