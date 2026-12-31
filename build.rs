use std::{env, fs, io, path::PathBuf};

fn main() -> io::Result<()> {
    println!("cargo:rerun-if-env-changed=AMEM_DEV_BASE");
    println!("cargo:rerun-if-env-changed=AMEM_PREVIEW_ID");
    // Preview and release artifacts share the target version in the manifest.
    let release = env!("CARGO_PKG_VERSION");
    let preview =
        env::var_os("AMEM_DEV_BASE").is_some() || env::var_os("AMEM_PREVIEW_ID").is_some();
    let display = if preview {
        format!("{release}+dev")
    } else {
        release.to_owned()
    };
    println!("cargo:rustc-env=AMEM_DISPLAY_VERSION={display}");
    let dir = PathBuf::from("harness/pi/ui/dist");
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut files = vec![dir.join("index.html")];
    if let Ok(assets) = fs::read_dir(dir.join("assets")) {
        for entry in assets {
            files.push(entry?.path());
        }
    }
    files.sort();
    let mut source = String::from("static UI: &[(&str, &[u8])] = &[\n");
    for path in files.into_iter().filter(|path| path.is_file()) {
        let relative = path.strip_prefix(&dir).expect("asset under UI directory");
        let url = relative.to_string_lossy().replace('\\', "/");
        let absolute = fs::canonicalize(&path)?;
        source.push_str(&format!(
            "({url:?}, include_bytes!({:?})),\n",
            absolute.to_string_lossy()
        ));
    }
    source.push_str("];\n");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    fs::write(out.join("ui.rs"), source)?;
    let runtime = dir.join("pi-runtime.mjs");
    if runtime.is_file() {
        fs::copy(runtime, out.join("pi-runtime.mjs"))?;
    } else {
        fs::write(out.join("pi-runtime.mjs"), [])?;
    }
    Ok(())
}
