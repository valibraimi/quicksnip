const RECORDING_LIBRARIES: [&str; 4] = ["d3d11", "dxgi", "mfplat", "mfreadwrite"];

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc") {
        return;
    }
    println!("cargo:rustc-link-arg=delayimp.lib");
    for library in RECORDING_LIBRARIES {
        println!("cargo:rustc-link-arg=/DELAYLOAD:{library}.dll");
    }
}
