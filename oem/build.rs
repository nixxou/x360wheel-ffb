// En 32 bits, les fonctions `extern "system"` sont exportées décorées (`_DllGetClassObject@12`) :
// COM cherche les noms simples, on les exporte aussi sous ce nom.
fn main() {
    if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("x86") {
        println!("cargo:rustc-cdylib-link-arg=/EXPORT:DllGetClassObject=_DllGetClassObject@12");
        println!("cargo:rustc-cdylib-link-arg=/EXPORT:DllCanUnloadNow=_DllCanUnloadNow@0");
    }
}
