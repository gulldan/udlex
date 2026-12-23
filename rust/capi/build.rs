//! Names the shared library by its file name. Without this a program can record
//! the path in Cargo's target directory and look for the library only there.

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    let name = match std::env::var("CARGO_CFG_TARGET_OS").as_deref() {
        Ok("linux") => "-soname,libudlex_capi.so",
        Ok("macos") => "-install_name,@rpath/libudlex_capi.dylib",
        _ => return,
    };
    println!("cargo::rustc-cdylib-link-arg=-Wl,{name}");
}
