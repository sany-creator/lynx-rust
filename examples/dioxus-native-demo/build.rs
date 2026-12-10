use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=src/app.css");
    println!("cargo:rerun-if-changed=src/app.lynx.css");
    if lynx_css_build::compile_global("src/app.css", "app.lynx.css").is_err() {
        let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR")).join("app.lynx.css");
        std::fs::copy("src/app.lynx.css", &out).expect("copy prebuilt src/app.lynx.css");
    }
}
