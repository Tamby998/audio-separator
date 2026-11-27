// hira-masina : separe les pistes d'une chanson, en local, sans internet.
//
//   hira-masina                      ouvre la fenetre
//   hira-masina chanson.mp3 [sortie] fait le travail dans le terminal
//   --sans-paroles                   separe les pistes sans transcrire
//   --wav                            sortie sans perte au lieu du MP3
//   --soigne                         separation plus poussee, deux fois plus lente
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod audio;
mod console;
mod moteur;
mod taches;

use std::path::PathBuf;

fn main() {
    let bruts: Vec<String> = std::env::args().skip(1).collect();
    let paroles = !bruts.iter().any(|a| a == "--sans-paroles");
    let soigne = bruts.iter().any(|a| a == "--soigne");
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

    let resultat = if let Some(entree) = arguments.first() {
        console::executer(entree, arguments.get(1), paroles, format, soigne)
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
            .with_inner_size([820.0, 600.0])
            .with_min_inner_size([620.0, 460.0])
            .with_title("hira-masina"),
        ..Default::default()
    };

    eframe::run_native(
        "hira-masina",
        options,
        Box::new(|cc| Ok(Box::new(app::App::new(cc)))),
    )
}
