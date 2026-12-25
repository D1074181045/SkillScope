fn main() {
    // Tauri 不會監看圖示檔；少了這行，換圖示後執行檔仍會沿用舊的。
    println!("cargo:rerun-if-changed=icons");
    tauri_build::build();
}
