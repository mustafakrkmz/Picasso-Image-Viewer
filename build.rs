fn main() {
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=assets/picasso.ico");
        winresource::WindowsResource::new()
            .set_icon("assets/picasso.ico")
            .compile()
            .expect("Could not embed the Picasso icon");
    }
}
