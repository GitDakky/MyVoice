mod audio;
mod automation;
mod ui;
use anyhow::{bail, Context, Result};
use myvoice::{captions::Format, transcribe_as, Input, Settings};
use std::{
    env,
    io::Write,
    path::{Path, PathBuf},
};
fn doctor() -> Result<()> {
    let (engine, model) = myvoice::resources()?;
    let engine = engine.is_file();
    let model = model.is_file();
    let ok = engine && model;
    println!(
        "{}",
        serde_json::json!({"version":env!("CARGO_PKG_VERSION"),"platform":env::consts::OS,"arch":env::consts::ARCH,"engine":engine,"model":model,"ok":ok})
    );
    anyhow::ensure!(
        ok,
        "Extract the complete MyVoice package, including the model and engine."
    );
    Ok(())
}
fn run() -> Result<()> {
    let mut args = env::args_os().skip(1);
    if args.len() == 0 {
        return ui::launch(false);
    }
    // Select automation before any other flag can read files or take an early exit.
    if env::args_os()
        .skip(1)
        .any(|arg| arg == "--stdio" || arg == "--allow-dir")
    {
        let args: Vec<_> = args.collect();
        anyhow::ensure!(
            args.len() == 3 && args[0] == "--stdio" && args[1] == "--allow-dir",
            "Use myvoice --stdio --allow-dir DIR without other options"
        );
        return automation::run(Path::new(&args[2]));
    }
    let mut cfg = Settings::default();
    let mut format = Format::Text;
    let mut files = Vec::new();
    let mut folder: Option<PathBuf> = None;
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--format") => {
                format = args
                    .next()
                    .context("Missing output format")?
                    .to_string_lossy()
                    .parse()?
            }
            Some("--transcribe") => {
                files.push(PathBuf::from(args.next().context("Missing file name")?))
            }
            Some("--output-dir") => {
                folder = Some(args.next().context("Missing output folder")?.into())
            }
            Some("--model") => cfg.model = Some(args.next().context("Missing model path")?.into()),
            Some("--language") => {
                cfg.language = args
                    .next()
                    .context("Missing language")?
                    .to_string_lossy()
                    .into_owned()
            }
            Some("--translate") => cfg.translate = true,
            Some("--paragraphs") => cfg.paragraphs = true,
            Some("--spoken-punctuation") => cfg.spoken_punctuation = true,
            Some("--style") => {
                use myvoice::styles::Style;
                cfg.style = match args.next().as_deref().and_then(|s| s.to_str()) {
                    Some("plain") => Style::Plain,
                    Some("clean") => Style::Clean,
                    Some("checklist") => Style::Checklist,
                    _ => bail!("Use --style with plain, clean or checklist"),
                };
            }
            Some("--dictionary") => {
                cfg.rules =
                    std::fs::read_to_string(args.next().context("Missing dictionary path")?)?
            }
            Some("--doctor") => return doctor(),
            Some("--check-ui") => return ui::check(),
            Some("--smoke-ui") => return ui::launch(true),
            Some("--version") => {
                println!("MyVoice {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            Some("--help" | "-h") => {
                println!("MyVoice • Offline dictation\nmyvoice --doctor | --version | --check-ui\nmyvoice --stdio --allow-dir DIR\nmyvoice --transcribe FILE [--transcribe FILE ... --output-dir DIR] [--language auto|en|fr|…] [--translate] [--model GGML] [--paragraphs] [--dictionary FILE] [--format txt|srt|vtt|json|md] [--style plain|clean|checklist] [--spoken-punctuation]");
                return Ok(());
            }
            _ => bail!("Unknown argument: {}", arg.to_string_lossy()),
        }
    }
    anyhow::ensure!(!files.is_empty(), "Missing --transcribe FILE");
    if let Some(dir) = folder {
        std::fs::create_dir_all(&dir).context("Cannot create output folder")?;
        let mut failed = 0;
        for file in files {
            match export(&dir, &file, &cfg, format) {
                Ok(path) => eprintln!("Saved {}", path.display()),
                Err(err) => {
                    failed += 1;
                    eprintln!("{}: {err:#}", file.display());
                }
            }
        }
        anyhow::ensure!(failed == 0, "{failed} file(s) failed");
    } else {
        anyhow::ensure!(files.len() == 1, "Use --output-dir DIR for multiple inputs");
        println!(
            "{}",
            transcribe_as(Input::File(files.remove(0)), &cfg, format)?
        );
    }
    Ok(())
}

fn export(dir: &Path, path: &Path, cfg: &Settings, format: Format) -> Result<PathBuf> {
    let out = dir
        .join(path.file_name().context("No file name")?)
        .with_extension(format.extension());
    anyhow::ensure!(!out.try_exists()?, "{} already exists", out.display());
    let text = transcribe_as(Input::File(path.into()), cfg, format)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    writeln!(tmp, "{text}")?;
    tmp.as_file().sync_all()?;
    tmp.persist_noclobber(&out)?;
    Ok(out)
}
fn main() {
    if let Err(e) = run() {
        eprintln!("MyVoice: {e:#}");
        std::process::exit(1);
    }
}
