//! Tauri-Programm: verbindet Index, Kataloge und Vorschaubilder mit der Oberfläche.

mod archive;
mod backup;
mod catalogs;
mod commands;
mod cutouts;
mod error;
mod extras;
mod galaxies;
mod importing;
mod lights;
mod maps;
mod net;
mod planning;
mod previews;
mod quality;
mod scopes;
mod sky;
mod solving;
mod state;
mod updates;
mod viewer;
mod weather;
mod wiki;

use state::AppState;
use tauri::Manager;

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.set_focus();
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .register_asynchronous_uri_scheme_protocol("vorschau", previews::handle_preview)
        .register_asynchronous_uri_scheme_protocol("pixel", viewer::handle_pixel)
        .register_asynchronous_uri_scheme_protocol("himmel", sky::handle_sky)
        .register_asynchronous_uri_scheme_protocol("karte", maps::handle_map)
        .setup(|app| {
            app.manage(AppState::start()?);
            // Ein Prüflauf soll sich nicht mit der App des Nutzers verwechseln lassen, die daneben offen sein kann.
            if std::env::var_os("STARGAZING_DATA").is_some()
                && let Some(window) = app.get_webview_window("main")
            {
                window.set_title("Stargazing (Prüflauf)")?;
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::list_projects,
            commands::get_project,
            commands::get_statistics,
            commands::get_storage,
            commands::get_roots,
            commands::set_roots,
            commands::removal_impact,
            commands::start_scan,
            commands::cancel_scan,
            commands::scan_status,
            commands::set_main_image,
            commands::set_title,
            commands::set_notes,
            commands::set_status,
            commands::link_location,
            commands::reveal_project,
            commands::reveal_image,
            commands::open_in_siril,
            commands::download_catalogs,
            commands::cancel_catalog_download,
            viewer::image_stretch,
            viewer::image_field,
            viewer::sky_field,
            solving::solve_image,
            sky::sky_photos,
            sky::prepare_sky_image,
            sky::sky_status,
            sky::sky_store,
            sky::sky_store_limit,
            sky::sky_store_clear,
            sky::download_sky_data,
            sky::sky_search,
            sky::constellation_figures,
            wiki::wikipedia_summary,
            wiki::open_wikipedia,
            archive::archive_offers,
            archive::cleanup_offers,
            archive::plan_archive,
            archive::plan_restore,
            archive::plan_cleanup,
            archive::plan_sort,
            archive::undo_job,
            archive::start_job,
            archive::resume_jobs,
            archive::discard_jobs,
            archive::skip_conflicts,
            archive::cancel_job,
            archive::job_list,
            archive::job_files,
            importing::seestar_devices,
            importing::seestar_read,
            importing::seestar_cancel,
            importing::import_target,
            importing::import_new_folder,
            importing::plan_import,
            lights::light_loupe,
            lights::reveal_light,
            quality::project_quality,
            quality::quality_start,
            quality::quality_cancel,
            quality::quality_status,
            quality::quality_counts,
            quality::set_kept,
            extras::night_chart,
            extras::duplicate_lights,
            extras::identical_images,
            extras::astrobin_settings,
            extras::set_astrobin_settings,
            extras::save_export,
            extras::light_summaries,
            extras::poster_settings,
            extras::set_poster_settings,
            planning::plan_places,
            planning::plan_place,
            planning::plan_save_place,
            planning::plan_default_place,
            planning::plan_tonight,
            planning::plan_week,
            scopes::scopes,
            scopes::set_scopes,
            maps::map_status,
            maps::map_download,
            maps::map_cancel,
            maps::map_remove,
            maps::search_towns,
            maps::add_town,
            maps::open_map_source,
            maps::place_positions,
            maps::add_place,
            maps::move_place,
            maps::remove_place,
            planning::plan_projects,
            planning::plan_spots,
            planning::plan_year,
            planning::plan_horizon,
            planning::plan_set_goal,
            planning::plan_goal_defaults,
            planning::plan_set_goal_defaults,
            planning::plan_assumed_place,
            planning::plan_set_assumed_place,
            planning::plan_wishes,
            planning::plan_save_wish,
            planning::plan_update_wish,
            planning::plan_remove_wish,
            planning::plan_weather_enabled,
            planning::plan_set_weather,
            planning::plan_weather,
            weather::open_weather_source,
            galaxies::galaxy_status,
            galaxies::download_galaxies,
            galaxies::cancel_galaxy_download,
            galaxies::image_galaxies,
            extras::author_name,
            extras::set_author_name,
            updates::app_version,
            updates::check_update,
            updates::open_update_page,
        ])
        .run(tauri::generate_context!())
        .expect("Die App konnte nicht starten");
}
