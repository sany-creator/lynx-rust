fn main() {
    println!("cargo:rerun-if-changed=src/app.css");
    lynx_css_build::compile_global("src/app.css", "app.lynx.css")
        .expect("compile src/app.css with lynx-cssc");
}
