use std::{env, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-env-changed=RUNE_OPEN_MUSIC_DIR");
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo output directory"));
    let data = match env::var_os("RUNE_OPEN_MUSIC_DIR") {
        None => "static PACK: Option<[&[u8]; 2]> = None;\n".to_owned(),
        Some(dir) => {
            let dir = fs::canonicalize(dir).expect("prepared music directory");
            let prelude = dir.join("prelude.mp3");
            let fugue = dir.join("fugue.mp3");
            for (path, expected) in [(&prelude, 3_221_075), (&fugue, 2_570_262)] {
                println!("cargo:rerun-if-changed={}", path.display());
                assert_eq!(fs::metadata(path).expect("prepared sample").len(), expected);
            }
            format!(
                "static PACK: Option<[&[u8]; 2]> = Some([include_bytes!({:?}), include_bytes!({:?})]);\n",
                prelude.to_str().expect("UTF-8 path"),
                fugue.to_str().expect("UTF-8 path")
            )
        }
    };
    fs::write(out.join("open_music.rs"), data).expect("write sample manifest");
}
