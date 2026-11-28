//! The exe file's icon: Pel's face, from `assets/pel.res` (made of `assets/pel.ico` by `scripts/icon_res.py`
//! and kept in the repository, so a build needs no resource compiler).
fn main() {
    println!("cargo:rerun-if-changed=assets/pel.res");
    println!("cargo:rustc-link-arg-bins={}/assets/pel.res", std::env::var("CARGO_MANIFEST_DIR").unwrap());
}
