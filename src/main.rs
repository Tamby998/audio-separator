// hira-masina : separe les pistes d'une chanson, en local, sans internet.
//
//   hira-masina                      ouvre la fenetre
//   hira-masina chanson.mp3 [sortie] fait le travail dans le terminal
//   --sans-paroles                   separe les pistes sans transcrire
//   --wav                            sortie sans perte au lieu du MP3
//   --langue mg|fr|en|auto           langue du chant (defaut : auto)
//   --soigne                         separation plus poussee, deux fois plus lente
//
//   hira-masina --arranger playback.mp3 --section 72 98 --fois 3
//                                    repete une partie, change la tonalite, colle
//   hira-masina --arranger playback.mp3 --version acoustique
//                                    fabrique une autre version du playback
//   hira-masina --rejouer notes.mid --instrument guitare --banque banque.sf2
//                                    rejoue les notes sur un autre instrument
//   hira-masina --arranger playback.mp3 --rejoue-sur guitare
//                                    rejoue la chanson sur un autre instrument
//   hira-masina --arranger playback.mp3 --rythme percussions
//                                    ajoute une rythmique calee sur les temps
//   hira-masina --temps chanson.mp3     montre la grille de temps trouvee
//   hira-masina --instruments playback.mp3
//                                    dit quels instruments jouent, et propose autre chose
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod arrangement;
mod audio;
mod console;
mod console_arrangement;
mod editeur;
mod etirement;
mod filtres;
mod forme_onde;
mod instruments;
mod lecture;
mod moteur;
mod tempo;
mod percussions;
mod rejouer;
mod rythmique;
mod taches;
mod transcription;
mod versions;

use std::path::PathBuf;

fn main() {
    let bruts: Vec<String> = std::env::args().skip(1).collect();
    let paroles = !bruts.iter().any(|a| a == "--sans-paroles");
    let soigne = bruts.iter().any(|a| a == "--soigne");
    let langue = bruts
        .iter()
        .position(|a| a == "--langue")
        .and_then(|i| bruts.get(i + 1))
        .and_then(|v| moteur::paroles::Langue::depuis_texte(v))
        .unwrap_or(moteur::paroles::Langue::Auto);
    let format = if bruts.iter().any(|a| a == "--wav") {
        moteur::Format::Wav
    } else {
        moteur::Format::Mp3
    };
    let arguments: Vec<PathBuf> = bruts
        .iter()
        .filter(|a| !a.starts_with("--"))
        .map(PathBuf::from)
        .collect();

    // Grille de temps : utile pour verifier le suivi.
    if let Some(position) = bruts.iter().position(|a| a == "--temps") {
        let resultat = (|| -> anyhow::Result<()> {
            let chemin = bruts
                .get(position + 1)
                .ok_or_else(|| anyhow::anyhow!("--temps attend un fichier audio"))?;
            let piste = audio::lire(std::path::Path::new(chemin))?;
            let grille = tempo::analyser(&piste)
                .ok_or_else(|| anyhow::anyhow!("aucune pulsation lisible"))?;
            println!("{:.1} bpm, {} temps, {} mesures", grille.bpm, grille.temps.len(), grille.mesures.len());
            let ecarts: Vec<f32> = grille.temps.windows(2).map(|p| p[1] - p[0]).collect();
            if !ecarts.is_empty() {
                let moyen = ecarts.iter().sum::<f32>() / ecarts.len() as f32;
                let mini = ecarts.iter().cloned().fold(f32::MAX, f32::min);
                let maxi = ecarts.iter().cloned().fold(0.0, f32::max);
                println!(
                    "ecart entre temps : {:.0} ms en moyenne, de {:.0} a {:.0} ms",
                    moyen * 1000.0, mini * 1000.0, maxi * 1000.0
                );
            }
            // Les instants, pour pouvoir les verifier ailleurs.
            if let Some(i) = bruts.iter().position(|a| a == "--sortie") {
                if let Some(sortie) = bruts.get(i + 1) {
                    let texte: Vec<String> =
                        grille.temps.iter().map(|t| format!("{t:.4}")).collect();
                    std::fs::write(sortie, texte.join("\n"))?;
                    println!("instants ecrits dans {sortie}");
                }
            }
            Ok(())
        })();
        if let Err(erreur) = resultat {
            eprintln!("Echec : {erreur:#}");
            std::process::exit(1);
        }
        return;
    }

    // Rejouer une partition sur un autre instrument.
    if let Some(position) = bruts.iter().position(|a| a == "--rejouer") {
        let valeur = |nom: &str| -> Option<&String> {
            bruts.iter().position(|a| a == nom).and_then(|i| bruts.get(i + 1))
        };
        let resultat = (|| -> anyhow::Result<()> {
            let midi = bruts
                .get(position + 1)
                .ok_or_else(|| anyhow::anyhow!("--rejouer attend un fichier MIDI"))?;
            let banque = valeur("--banque")
                .ok_or_else(|| anyhow::anyhow!("--banque attend un fichier .sf2"))?;
            let instrument = valeur("--instrument")
                .and_then(|v| rejouer::par_nom(v))
                .ok_or_else(|| {
                    let noms: Vec<&str> = rejouer::INSTRUMENTS.iter().map(|i| i.nom).collect();
                    anyhow::anyhow!("--instrument parmi : {}", noms.join(", "))
                })?;
            let sortie = valeur("--sortie")
                .cloned()
                .unwrap_or_else(|| format!("{midi}.mp3"));
            println!("{} : {}", instrument.nom, instrument.pour);
            let dernier = std::cell::Cell::new(u32::MAX);
            let piste = rejouer::rendre(
                std::path::Path::new(midi),
                std::path::Path::new(banque),
                instrument,
                44_100,
                &|f| {
                    let p = (f * 100.0).round() as u32;
                    if p != dernier.get() {
                        dernier.set(p);
                        print!("\rsynthese : {p:>3} %");
                        use std::io::Write;
                        let _ = std::io::stdout().flush();
                    }
                },
            )?;
            audio::ecrire_mp3(std::path::Path::new(&sortie), &piste)?;
            println!("\rEcrit : {sortie} ({:.0} s)          ", piste.duree_secondes());
            Ok(())
        })();
        if let Err(erreur) = resultat {
            eprintln!("Echec : {erreur:#}");
            std::process::exit(1);
        }
        return;
    }

    // La reconnaissance d'instruments a sa propre ligne de commande.
    if let Some(position) = bruts.iter().position(|a| a == "--instruments") {
        let resultat = match bruts.get(position + 1) {
            Some(chemin) => instruments::rapport_terminal(std::path::Path::new(chemin)),
            None => Err(anyhow::anyhow!("--instruments attend un fichier audio")),
        };
        if let Err(erreur) = resultat {
            eprintln!("Echec : {erreur:#}");
            std::process::exit(1);
        }
        return;
    }

    // L'arrangement a sa propre ligne de commande.
    if let Some((entree, reglages)) = console_arrangement::depuis_arguments(&bruts) {
        if let Err(erreur) = console_arrangement::executer(&entree, &reglages) {
            eprintln!("Echec : {erreur:#}");
            std::process::exit(1);
        }
        return;
    }

    let resultat = if let Some(entree) = arguments.first() {
        console::executer(entree, arguments.get(1), paroles, format, langue, soigne)
    } else {
        fenetre().map_err(|e| anyhow::anyhow!("{e}"))
    };

    if let Err(erreur) = resultat {
        eprintln!("Echec : {erreur:#}");
        std::process::exit(1);
    }
}

fn fenetre() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1040.0, 880.0])
            .with_min_inner_size([820.0, 620.0])
            .with_title("hira-masina"),
        ..Default::default()
    };

    eframe::run_native(
        "hira-masina",
        options,
        Box::new(|cc| Ok(Box::new(app::App::new(cc)))),
    )
}
