use super::{
    Path, Value, continuity, exports,
    files::*,
    json,
    pipeline::{self, Config},
    review, sprites,
};
use std::ffi::OsString;

const USAGE: &str = "canvastty-rs --mascot
  prepare IMAGE PROJECT
  qa character.json [--approve NOTES]
  build character.json [--template PATH_TO_V2_PLUGIN_TEMPLATE]
  preview character.json --action NAME [--cycles N] [--height PX]
  reference --set DIRECTORY|motion.json --action NAME --output DIRECTORY
  continuity character.json
  finalize character.json [--draft] [--install-approved] [--verify-only]
  export motion.json|frames.js FILE.zip
  import FILE.zip DIRECTORY";

pub(super) fn run(args: &[OsString]) -> Result<Value> {
    let [action, arg, rest @ ..] = args else {
        return Err(USAGE.into());
    };
    let path = Path::new(arg);
    match (action.to_str(), rest) {
        (Some("prepare"), [dest]) => prepare(path, Path::new(dest)),
        (Some("export"), [dest]) => {
            sprites::export(path, Path::new(dest))?;
            Ok(json!({"archive":Path::new(dest)}))
        }
        (Some("import"), [dest]) => Ok(json!({"motion":sprites::import(path,Path::new(dest))?})),
        (Some("qa"), []) => pipeline::qa(&Config::open(path)?, None),
        (Some("qa"), [mode, notes]) if mode == "--approve" => pipeline::qa(
            &Config::open(path)?,
            Some(notes.to_str().ok_or("Нужен текст в UTF-8")?),
        ),
        (Some("build"), []) => sprites::build(&Config::open(path)?),
        (Some("build"), [flag, template]) if flag == "--template" => {
            sprites::build_with_template(&Config::open(path)?, Some(Path::new(template)))
        }
        (Some("preview"), flags) if flags.len().is_multiple_of(2) => {
            let (mut action, mut cycles, mut height) = (None, None, None);
            for [flag, arg] in flags.as_chunks::<2>().0 {
                let value = arg.to_str().ok_or(USAGE)?;
                match flag.to_str() {
                    Some("--action") if action.is_none() => action = Some(value),
                    Some("--cycles") if cycles.is_none() => {
                        cycles = Some(value.parse().map_err(err)?)
                    }
                    Some("--height") if height.is_none() => {
                        height = Some(value.parse().map_err(err)?)
                    }
                    _ => return Err(USAGE.into()),
                }
            }
            exports::preview(
                &Config::open(path)?,
                action.ok_or(USAGE)?,
                cycles.unwrap_or(2),
                height.unwrap_or(520),
            )
        }
        (Some("reference"), _) if args.len() == 7 => {
            let (mut set, mut action, mut output) = (None, None, None);
            for [flag, arg] in args[1..].as_chunks::<2>().0 {
                match flag.to_str() {
                    Some("--action") if action.is_none() => action = arg.to_str(),
                    Some("--set") if set.is_none() => set = Some(Path::new(arg)),
                    Some("--output") if output.is_none() => output = Some(Path::new(arg)),
                    _ => return Err(USAGE.into()),
                }
            }
            exports::reference(
                set.ok_or(USAGE)?,
                action.ok_or(USAGE)?,
                output.ok_or(USAGE)?,
            )
        }
        (Some("continuity"), []) => {
            let cfg = Config::open(path)?;
            continuity::measure(&cfg, &sprites::Build::verify(&cfg)?)
        }
        (Some("finalize"), flags)
            if flags.iter().all(|s| {
                matches!(
                    s.to_str(),
                    Some("--draft" | "--install-approved" | "--verify-only")
                )
            }) =>
        {
            let has = |flag: &str| flags.iter().any(|s| s == flag);
            review::finalize(
                &Config::open(path)?,
                has("--draft"),
                has("--install-approved"),
                has("--verify-only"),
            )
        }
        _ => Err(USAGE.into()),
    }
}
pub(crate) fn command(args: impl Iterator<Item = OsString>) {
    let args = args.collect::<Vec<_>>();
    if args.is_empty() || args == ["--help"] {
        println!("{USAGE}");
        return;
    }
    match run(&args) {
        Ok(report) => println!("{report}"),
        Err(e) => {
            eprintln!("CanvasTTY · {e}");
            std::process::exit(1)
        }
    }
}
