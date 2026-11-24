pub mod commands;
pub mod config;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![commands::app::get_build_info])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
