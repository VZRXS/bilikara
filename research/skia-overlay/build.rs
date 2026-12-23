//! Only the `nvenc` experiment has native code of its own.
fn main() {
    println!("cargo:rerun-if-changed=src/nvenc.c");
    println!("cargo:rerun-if-env-changed=NV_CODEC_HEADERS");
    #[cfg(feature = "nvenc")]
    {
        let headers = std::env::var("NV_CODEC_HEADERS")
            .expect("NV_CODEC_HEADERS: nv-codec-headers include directory");
        cc::Build::new()
            .file("src/nvenc.c")
            .include(headers)
            .compile("bilikara_nvenc_poc");
        println!("cargo:rustc-link-lib=dl");
    }
}
