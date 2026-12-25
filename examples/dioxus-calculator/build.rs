fn main() {
    println!("cargo:rerun-if-changed=src/calculator.css");
    lynx_css_build::compile_global("src/calculator.css", "calculator.lynx.css")
        .expect("compile src/calculator.css with lynx-cssc");
}
