//! Puts the built page (`web/dist`) into the program, compressed.
use std::{env, fs, io::Write, path::Path};

const FILES: [&str; 5] = ["index.html", "app.js", "app.css", "icon.svg", "world.json"];

fn main() {
    let out = env::var("OUT_DIR").unwrap();
    println!("cargo:rerun-if-changed=build.rs");
    for name in FILES {
        let path = Path::new("web/dist").join(name);
        println!("cargo:rerun-if-changed={}", path.display());
        let Ok(data) = fs::read(&path) else {
            panic!(
                "{} is missing. Build the page first: cd web && npm ci && npm run build",
                path.display()
            );
        };
        let file = fs::File::create(Path::new(&out).join(format!("{name}.gz"))).unwrap();
        let mut gz = flate2::write::GzEncoder::new(file, flate2::Compression::best());
        gz.write_all(&data).unwrap();
        gz.finish().unwrap();
    }
}
