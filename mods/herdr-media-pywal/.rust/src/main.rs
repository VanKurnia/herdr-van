//! Thin argument-parsing binary over the `pywal` library.
//!
//! Contract (from `main.js`): the last non-empty line of stdout is one JSON
//! object. Normal runs print `{"ok":true,...}` and exit 0; bad input prints
//! `{"ok":false,"error":...}` and exits 1.

use std::process::ExitCode;

struct Args {
    cover: Option<String>,
    app_home: Option<String>,
    size: String,
    data_dir: Option<String>,
    title: String,
    write_pi_theme: bool,
    pi_agent_dir: Option<String>,
    write_pig_theme: bool,
    pig_agent_dir: Option<String>,
    base: bool,
}

fn parse(argv: &[String]) -> Result<Args, String> {
    let mut out = Args {
        cover: None,
        app_home: None,
        size: "2560x1440".to_string(),
        data_dir: None,
        title: String::new(),
        write_pi_theme: false,
        pi_agent_dir: None,
        write_pig_theme: false,
        pig_agent_dir: None,
        base: false,
    };
    let mut i = 0;
    while i < argv.len() {
        match argv[i].as_str() {
            "--cover" => {
                i += 1;
                out.cover = Some(argv.get(i).ok_or("--cover needs a value")?.clone());
            }
            "--app-home" => {
                i += 1;
                out.app_home = Some(argv.get(i).ok_or("--app-home needs a value")?.clone());
            }
            "--size" => {
                i += 1;
                out.size = argv.get(i).ok_or("--size needs a value")?.clone();
            }
            "--data-dir" => {
                i += 1;
                out.data_dir = Some(argv.get(i).ok_or("--data-dir needs a value")?.clone());
            }
            "--title" => {
                i += 1;
                out.title = argv.get(i).ok_or("--title needs a value")?.clone();
            }
            "--write-pi-theme" => out.write_pi_theme = true,
            "--pi-agent-dir" => {
                i += 1;
                out.pi_agent_dir = Some(
                    argv
                        .get(i)
                        .ok_or("--pi-agent-dir needs a value")?
                        .clone(),
                );
            }
            "--write-pig-theme" => out.write_pig_theme = true,
            "--pig-agent-dir" => {
                i += 1;
                out.pig_agent_dir = Some(
                    argv
                        .get(i)
                        .ok_or("--pig-agent-dir needs a value")?
                        .clone(),
                );
            }
            "--base" => out.base = true,
            other => return Err(format!("unknown argument: {other}")),
        }
        i += 1;
    }
    if out.app_home.is_none() {
        return Err("--app-home is required".to_string());
    }
    Ok(out)
}

fn parse_size(size: &str) -> Result<(u32, u32), String> {
    let lowered = size.to_lowercase();
    let (w, h) = lowered
        .split_once('x')
        .ok_or_else(|| format!("bad --size: {size}"))?;
    let w: u32 = w.trim().parse().map_err(|_| format!("bad --size: {size}"))?;
    let h: u32 = h.trim().parse().map_err(|_| format!("bad --size: {size}"))?;
    Ok((w, h))
}

fn fail(message: String) -> ExitCode {
    println!(
        "{}",
        serde_json::json!({"ok": false, "error": message})
    );
    ExitCode::from(1)
}

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let args = match parse(&argv) {
        Ok(a) => a,
        Err(e) => return fail(e),
    };
    let home = std::path::PathBuf::from(args.app_home.as_deref().unwrap_or("."));
    if args.base {
        return match pywal::restore_base(
            &home,
            args.write_pi_theme,
            args.pi_agent_dir.as_deref(),
            args.write_pig_theme,
            args.pig_agent_dir.as_deref(),
        ) {
            Ok(v) => {
                println!("{v}");
                ExitCode::SUCCESS
            }
            Err(e) => fail(e),
        };
    }
    let Some(cover) = args.cover else {
        return fail("--cover is required unless --base is given".to_string());
    };
    let size = match parse_size(&args.size) {
        Ok(s) => s,
        Err(e) => return fail(e),
    };
    let data_dir = match args.data_dir.clone() {
        Some(d) => std::path::PathBuf::from(d),
        None => home.join("data").join("herdr-van").join("herdr-media-pywal"),
    };
    match pywal::generate(
        std::path::Path::new(&cover),
        &home,
        &data_dir,
        size,
        &args.title,
        args.write_pi_theme,
        args.pi_agent_dir.as_deref(),
        args.write_pig_theme,
        args.pig_agent_dir.as_deref(),
    ) {
        Ok(out) => {
            println!("{}", out.payload);
            ExitCode::SUCCESS
        }
        Err(e) => fail(e),
    }
}
