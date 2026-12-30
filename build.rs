/// L'application web se modifie dans « RT Link Mobile », à côté de RT One ; `web` en est la copie, la seule que le Mac reçoit.
fn copy_web() {
    let from = std::path::Path::new("../../RT Link Mobile");
    println!("cargo:rerun-if-changed=web");
    for f in ["index.html", "styles.css", "app.js", "live-worker.js", "worklets.js", "sw.js", "manifest.json", "icons/icon-192.png", "icons/icon-512.png"] {
        let (src, dst) = (from.join(f), std::path::Path::new("web").join(f));
        let Ok(new) = std::fs::read(&src) else { continue };
        println!("cargo:rerun-if-changed={}", src.display());
        let when = |p: &std::path::Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
        if std::fs::read(&dst).ok().as_ref() != Some(&new) {
            // La copie a été modifiée elle-même, après l'original : rien n'est perdu, c'est à vous de les réunir.
            if when(&dst) > when(&src) {
                println!("cargo:warning=web/{f} est plus récent que « RT Link Mobile/{f} » : copie laissée telle quelle");
                continue;
            }
            let _ = std::fs::create_dir_all(dst.parent().unwrap());
            std::fs::write(&dst, new).unwrap();
        }
    }
}

fn main() {
    copy_web();
    // Time stretch (src/stretch.rs). Toujours optimisé : il tourne pendant la diffusion.
    println!("cargo:rerun-if-changed=vendor/stretch");
    cc::Build::new().cpp(true).std("c++14").warnings(false).opt_level(3).define("NDEBUG", None).include("vendor/stretch").file("vendor/stretch/shim.cpp").compile("rtstretch");
    #[cfg(target_os = "windows")]
    {
        println!("cargo:rerun-if-changed=assets/icon.ico");
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        res.set("ProductName", "RT One");
        res.set("FileDescription", "RT One — Programme Musical");
        if let Err(e) = res.compile() {
            println!("cargo:warning=Impossible d'intégrer l'icône Windows : {e}");
        }
    }
}
