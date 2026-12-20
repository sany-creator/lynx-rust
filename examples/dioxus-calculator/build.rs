use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=src/calculator.css");
    println!("cargo:rerun-if-changed=src/calculator.lynx.css");
    if lynx_css_build::compile_global("src/calculator.css", "calculator.lynx.css").is_err() {
        let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR"))
            .join("calculator.lynx.css");
        std::fs::copy("src/calculator.lynx.css", &out)
            .expect("copy prebuilt src/calculator.lynx.css");
    }
}
