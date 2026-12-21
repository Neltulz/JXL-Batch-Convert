#[cfg(windows)]
#[allow(dead_code)]
mod admission_lease;
#[allow(dead_code)]
mod archive_create;
#[cfg(windows)]
#[allow(dead_code)]
mod archive_preview;
#[allow(dead_code)]
mod archive_publish;
#[allow(dead_code)]
mod archive_verify;
#[cfg(windows)]
#[allow(dead_code)]
mod archive_verify_stream;
#[allow(dead_code)]
mod avif_decode;
#[allow(dead_code)]
mod avif_output;
#[allow(dead_code)]
mod avif_validation;
#[allow(dead_code)]
mod batch_adapter;
mod batch_artifact_inventory;
#[allow(dead_code)]
mod batch_coordinator;
#[allow(dead_code)]
mod batch_scheduler;
#[allow(dead_code)]
mod batch_service;
#[cfg(windows)]
#[allow(dead_code)]
mod bmp_pixel_batch;
#[allow(dead_code)]
mod bmp_png_compare;
#[allow(dead_code)]
mod bmp_verify;
mod catalog;
#[allow(dead_code)]
mod checkpoint;
#[allow(dead_code)]
mod checkpoint_archive;
#[allow(dead_code)]
mod checkpointed_batch;
mod publication_phase;
mod batch_staging;
#[allow(dead_code)]
mod cpu_info;
#[cfg(windows)]
#[allow(dead_code)]
mod delete_review;
mod diagnostics;
mod diagnostics_clipboard;
mod diagnostics_commands;
mod drop_intake;
#[allow(dead_code)]
mod electron_migration_inventory;
#[allow(dead_code)]
mod electron_original_import;
mod electron_preview_commands;
#[allow(dead_code)]
mod electron_queue_import;
#[allow(dead_code)]
mod encoder_arguments;
mod encoder_binding;
#[allow(dead_code)]
mod encoder_capabilities;
mod encoder_capability_commands;
#[allow(dead_code)]
mod encoder_grants;
#[cfg(windows)]
#[allow(dead_code)]
mod exr_batch;
#[cfg(windows)]
#[allow(dead_code)]
mod exr_bounded_preview;
#[allow(dead_code)]
mod exr_channel_commands;
#[allow(dead_code)]
mod exr_decode;
#[allow(dead_code)]
mod exr_inspection;
#[allow(dead_code)]
mod exr_output;
#[cfg(windows)]
#[allow(dead_code)]
mod exr_preview_adapter;
#[allow(dead_code)]
mod exr_previews;
#[allow(dead_code)]
mod exr_rgb_compare;
#[cfg(windows)]
#[allow(dead_code)]
mod exr_rgb_executor;
#[allow(dead_code)]
mod exr_rgb_pipeline;
#[allow(dead_code)]
mod exr_samples;
mod file_details_commands;
#[cfg(windows)]
mod animation_metadata;
mod file_picker;
#[cfg(windows)]
#[allow(dead_code)]
mod gif_batch;
#[cfg(windows)]
#[allow(dead_code)]
mod gif_reference;
#[cfg(windows)]
mod gif_metadata;
#[cfg(windows)]
#[allow(dead_code)]
mod heic_batch;
#[cfg(windows)]
#[allow(dead_code)]
mod heic_reference;
#[allow(dead_code)]
mod icc_profile;
#[allow(dead_code)]
mod iff_batch;
#[cfg(windows)]
#[allow(dead_code)]
mod iff_bounded_preview;
#[allow(dead_code)]
mod iff_decode;
#[allow(dead_code)]
mod iff_inspection;
#[allow(dead_code)]
mod iff_output;
#[allow(dead_code)]
mod iff_owned_scratch;
#[allow(dead_code)]
mod iff_preview_cleanup;
#[cfg(windows)]
#[allow(dead_code)]
mod iff_preview_commands;
#[cfg(windows)]
#[allow(dead_code)]
mod iff_preview_quota;
#[allow(dead_code)]
mod iff_previews;
#[cfg(windows)]
#[allow(dead_code)]
mod iff_rgb_executor;
#[allow(dead_code)]
mod iff_rgb_verify;
#[cfg(windows)]
#[allow(dead_code)]
mod iff_rgba16_conversion;
#[cfg(windows)]
#[allow(dead_code)]
mod iff_safe_preview;
#[allow(dead_code)]
mod image_metadata;
#[allow(dead_code)]
mod input_validation;
#[cfg(windows)]
mod windows_cloud;
#[cfg(windows)]
#[allow(dead_code)]
mod jfif_lossy;
#[cfg(windows)]
mod lossless_jfif;
#[cfg(windows)]
#[allow(dead_code)]
mod joined_pipe;
#[allow(dead_code)]
mod jpeg_batch;
#[allow(dead_code)]
#[allow(dead_code)]
mod jpeg_exif;
#[allow(dead_code)]
mod jpeg_icc;
mod jpeg_inspection;
mod jpeg_metadata;
#[allow(dead_code)]
mod jpeg_reconstruction;
#[cfg(windows)]
#[allow(dead_code)]
mod jxr_batch;
#[allow(dead_code)]
mod jxr_decode;
#[cfg(windows)]
#[allow(dead_code)]
mod jxr_icc_protocol;
#[cfg(windows)]
#[allow(dead_code)]
mod jxr_preview;
#[cfg(windows)]
#[allow(dead_code)]
mod jxr_preview_adapter;
#[cfg(windows)]
#[allow(dead_code)]
mod jxr_sdr_conversion;
#[allow(dead_code)]
mod jxr_verification;
#[allow(dead_code)]
mod mixed_batch;
mod image_signature;
#[allow(dead_code)]
mod mixed_service;
#[allow(dead_code)]
mod move_review;
#[cfg(windows)]
#[allow(dead_code)]
mod original_archive_coordinator;
#[cfg(windows)]
#[allow(dead_code)]
mod original_auto_move;
#[cfg(windows)]
#[allow(dead_code)]
mod original_delete_transaction;
#[cfg(windows)]
#[allow(dead_code)]
mod original_eligibility;
#[allow(dead_code)]
mod original_journal;
#[allow(dead_code)]
mod original_move;
#[cfg(windows)]
#[allow(dead_code)]
mod original_move_coordinator;
#[allow(dead_code)]
mod original_move_recovery;
#[allow(dead_code)]
mod original_move_transaction;
#[allow(dead_code)]
mod original_move_windows;
#[allow(dead_code)]
mod original_protection;
#[cfg(windows)]
#[allow(dead_code)]
mod original_protection_evidence;
#[cfg(windows)]
#[allow(dead_code)]
mod original_recycle;
#[cfg(windows)]
#[allow(dead_code)]
mod original_review_commands;
#[cfg(windows)]
#[allow(dead_code)]
mod original_review_receipts;
#[cfg(windows)]
#[allow(dead_code)]
mod original_action_retry;
#[cfg(windows)]
mod original_retry_store;
#[cfg(windows)]
mod original_retry_service;
#[cfg(windows)]
#[allow(dead_code)]
mod original_retry_commands;
#[allow(dead_code)]
mod output_commit;
#[allow(dead_code)]
mod output_naming;
#[allow(dead_code)]
mod output_publish;
mod output_collision;
#[cfg(windows)]
mod output_reveal;
#[cfg(all(windows, feature = "experimental-batch"))]
mod output_reveal_commands;
#[allow(dead_code)]
mod output_times;
#[allow(dead_code)]
mod output_transaction;
#[allow(dead_code)]
mod pixel_conversion;
mod png_batch;
mod near_comparison;
#[allow(dead_code)]
mod png_metadata;
#[allow(dead_code)]
#[allow(dead_code)]
mod png_samples;
mod srgb_profile;
#[cfg(windows)]
#[allow(dead_code)]
mod polled_pipe;
#[allow(dead_code)]
mod process_runner;
#[allow(dead_code)]
mod queue_recovery;
#[allow(dead_code)]
mod raster_batch;
#[allow(dead_code)]
mod raster_decode;
#[allow(dead_code)]
mod raster_inspection;
#[cfg(windows)]
#[allow(dead_code)]
mod recovered_registry;
#[cfg(all(windows, feature = "experimental-batch"))]
mod recovery_archive_review;
#[cfg(windows)]
#[allow(dead_code)]
mod recovery_archive_selection;
#[cfg(all(windows, feature = "experimental-batch"))]
mod recovery_commands;
#[cfg(all(windows, feature = "experimental-batch"))]
mod recovery_cleanup;
#[cfg(windows)]
mod recovery_handoff;
mod recovery_inspection;
#[cfg(windows)]
#[allow(dead_code)]
mod recycle_native_protocol;
#[cfg(windows)]
#[allow(dead_code)]
mod recycle_native_review;
#[cfg(windows)]
#[allow(dead_code)]
mod recycle_review;
#[allow(dead_code)]
mod resource_estimate;
#[allow(dead_code)]
mod resource_monitor;
#[cfg(windows)]
#[allow(dead_code)]
mod restricted_scratch;
mod results_export;
mod results_export_commands;
#[allow(dead_code)]
mod retry;
#[allow(dead_code)]
mod saved_queue_commands;
#[cfg(all(windows, feature = "experimental-batch"))]
mod saved_for_later;
#[cfg(all(windows, feature = "experimental-batch"))]
mod saved_for_later_commands;
#[cfg(windows)]
mod user_protection;
#[allow(dead_code)]
mod saved_queue_export;
#[allow(dead_code)]
mod saved_queue_import;
#[allow(dead_code)]
mod saved_queue_schema;
#[allow(dead_code)]
mod saved_queue_storage;
#[allow(dead_code)]
mod settings;
#[allow(dead_code)]
mod settings_commands;
mod settings_open_commands;
mod help_commands;
mod history_visibility;
mod settings_import_commands;
#[allow(dead_code)]
mod settings_import_store;
#[allow(dead_code)]
mod settings_migration;
#[allow(dead_code)]
mod settings_replace_store;
#[allow(dead_code)]
mod source_identity;
#[allow(dead_code)]
mod source_untagged;
mod stage_cleanup;
mod still_format;
#[cfg(windows)]
mod still_batch;
#[cfg(windows)]
#[allow(dead_code)]
mod stage_process;
#[cfg(windows)]
#[allow(dead_code)]
mod tga_batch;
#[cfg(windows)]
#[allow(dead_code)]
mod tga_reference;
#[allow(dead_code)]
mod thumbnail;
mod thumbnail_commands;
#[cfg(windows)]
#[allow(dead_code)]
mod tiff_batch;
#[cfg(windows)]
#[allow(dead_code)]
mod tiff_conversion;
#[cfg(windows)]
#[allow(dead_code)]
mod tiff_reference;
#[cfg(windows)]
#[allow(dead_code)]
mod unresolved_output_gate;
#[allow(dead_code)]
mod verification;
#[cfg(windows)]
#[allow(dead_code)]
mod webp_batch;
#[cfg(windows)]
#[allow(dead_code)]
mod webp_reference;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    use tauri::Manager;
    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(file_picker::PickerState::default())
        .manage(encoder_grants::EncoderGrants::default())
        .manage(drop_intake::DropState::default())
        .manage(thumbnail_commands::ThumbnailState::default())
        .manage(electron_preview_commands::ElectronPreviewState::default())
        .setup(|app| {
            #[cfg(all(windows, feature = "experimental-batch"))]
            app.manage(std::sync::Arc::new(
                recovery_archive_selection::ArchiveGrants::default(),
            ));
            #[cfg(all(windows, feature = "experimental-iff-preview"))]
            app.manage(std::sync::Arc::new(
                iff_preview_commands::PreviewState::default(),
            ));
            let data = app.path().app_data_dir()?;
            #[cfg(all(windows, feature = "experimental-batch"))]
            app.manage(std::sync::Arc::new(recovery_cleanup::Reviews::default()));
            #[cfg(all(windows, feature = "experimental-batch"))]
            {
                // Only an atomically created new directory can be attested as
                // fresh. Failure leaves the profile on conservative policies.
                let _ = recovered_registry::prepare_new_profile(&data);
            }
            #[cfg(debug_assertions)]
            let resources = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .parent()
                .ok_or("Project root unavailable")?
                .to_path_buf();
            #[cfg(not(debug_assertions))]
            let resources = app.path().resource_dir()?;
            let encoder = resources.join("bin").join("cjxl.exe");
            let threads = std::thread::available_parallelism()
                .map(usize::from)
                .unwrap_or(1);
            let service = settings_commands::SettingsService::new(
                data.clone(),
                encoder.to_string_lossy().into_owned(),
                threads,
            )?;
            app.manage(std::sync::Arc::new(service));
            #[cfg(feature = "experimental-batch")]
            {
                let journal = data.join("batch-journal");
                let scratch = data.join("batch-scratch");
                std::fs::create_dir_all(&journal)?;
                std::fs::create_dir_all(&scratch)?;
                #[cfg(windows)]
                {
                    let recovery_root = data.clone();
                    let recovery_journal = journal.clone();
                    // Avoid blocking the renderer on recovery I/O. If another
                    // batch owns the lease, the next admission retries cleanup.
                    std::thread::spawn(move || {
                        if let Ok(lease) = admission_lease::acquire(&recovery_root) {
                            if let Err(error) = output_transaction::cleanup_abandoned(&recovery_journal, &lease) {
                                eprintln!("[JXL] Startup temporary cleanup deferred: {error}");
                            }
                        }
                    });
                }
                let catalog =
                    std::sync::Arc::new(app.state::<drop_intake::DropState>().catalog_view());
                app.manage(batch_adapter::BatchAdapter::new(
                    catalog,
                    batch_adapter::TrustedBatchPaths {
                        checkpoint: data.join("batch-queue.json"),
                        journal,
                        scratch_root: scratch,
                        reference_decoder: resources.join("bin/imagemagick/magick.exe"),
                        encoder: encoder.clone(),
                        decoder: resources.join("bin/djxl.exe"),
                        inspector: resources.join("bin/jxlinfo.exe"),
                    },
                ));
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() != "main" {
                return;
            }
            if let tauri::WindowEvent::DragDrop(tauri::DragDropEvent::Drop { paths, position }) = event {
                use tauri::Emitter;
                window.state::<drop_intake::DropState>().grant(paths);
                let payload = drop_intake::AuthorizedDrop {
                    paths,
                    position: *position,
                };
                if let Err(error) = window.emit_to(window.label(), "jxl://authorized-drop", payload)
                {
                    eprintln!("Could not deliver authorized file drop: {error}");
                }
            }
        });
    // The Cargo feature is a hard build-time gate and is absent from default builds.
    #[cfg(not(any(feature = "experimental-batch", feature = "experimental-iff-preview")))]
    let builder = builder.invoke_handler(tauri::generate_handler![
        encoder_capability_commands::encoder_capabilities,
        encoder_capability_commands::select_encoder,
        file_details_commands::file_details,
        exr_channel_commands::exr_channels,
        saved_queue_commands::save_queue,
        results_export_commands::export_results,
        diagnostics_commands::copy_diagnostics,
        saved_queue_commands::load_queue,
        recovery_inspection::inspect_recovery_entry,
        settings_open_commands::open_settings,
        settings_open_commands::open_user_data,
        help_commands::open_help_link,
        settings_commands::bootstrap,
        settings_commands::save_settings,
        settings_import_commands::import_settings,
        settings_commands::reset_settings,
        electron_preview_commands::preview_electron_history,
        electron_preview_commands::import_previewed_electron_settings,
        drop_intake::intake_dropped_paths,
        drop_intake::cancel_intake,
        file_picker::select_files,
        file_picker::select_folder,
        thumbnail_commands::thumbnail,
        thumbnail_commands::preview_details
    ]);
    #[cfg(all(
        feature = "experimental-batch",
        not(feature = "experimental-iff-preview")
    ))]
    let builder = builder.invoke_handler(tauri::generate_handler![
        encoder_capability_commands::encoder_capabilities,
        encoder_capability_commands::select_encoder,
        file_details_commands::file_details,
        exr_channel_commands::exr_channels,
        saved_queue_commands::save_queue,
        results_export_commands::export_results,
        diagnostics_commands::copy_diagnostics,
        saved_queue_commands::load_queue,
        recovery_inspection::inspect_recovery_entry,
        settings_open_commands::open_settings,
        settings_open_commands::open_user_data,
        help_commands::open_help_link,
        settings_commands::bootstrap,
        settings_commands::save_settings,
        settings_import_commands::import_settings,
        settings_commands::reset_settings,
        electron_preview_commands::preview_electron_history,
        electron_preview_commands::import_previewed_electron_settings,
        drop_intake::intake_dropped_paths,
        drop_intake::cancel_intake,
        file_picker::select_files,
        file_picker::select_folder,
        thumbnail_commands::thumbnail,
        thumbnail_commands::preview_details,
        file_picker::select_output_directory,
        #[cfg(windows)]
        file_picker::authorize_output_directory,
        #[cfg(windows)]
        file_picker::authorize_selected_input_directory,
        #[cfg(windows)]
        settings_commands::clear_previous_results,
        #[cfg(windows)]
        settings_commands::clear_archived_queues,
        #[cfg(windows)]
        settings_commands::dismiss_original_reviews,
        #[cfg(windows)]
        batch_adapter::output_publication_blocked,
        #[cfg(windows)]
        saved_for_later_commands::list_saved_for_later,
        #[cfg(windows)]
        saved_for_later_commands::save_for_later,
        #[cfg(windows)]
        saved_for_later_commands::save_queued_for_later,
        #[cfg(windows)]
        saved_for_later_commands::restore_saved_for_later,
        #[cfg(windows)]
        saved_for_later_commands::forget_saved_for_later,
        batch_adapter::restore_renderer_session,
        batch_adapter::start_batch,
        batch_adapter::cancel_batch,
        batch_adapter::cancel_background_moves,
        batch_adapter::pause_batch,
        #[cfg(windows)]
        recovery_commands::recover_queue,
        #[cfg(windows)]
        recovery_cleanup::preview_recovery_cleanup,
        #[cfg(windows)]
        recovery_cleanup::commit_recovery_cleanup,
        recovery_commands::initialize_recovery_registry,
        #[cfg(windows)]
        recovery_commands::archive_queue,
        #[cfg(windows)]
        recovery_commands::recover_archived_queue,
        #[cfg(windows)]
        recovery_archive_review::review_archived_queue,
        #[cfg(windows)]
        output_reveal_commands::reveal_output,
        #[cfg(windows)]
        output_reveal_commands::reveal_saved_output,
        #[cfg(feature = "experimental-original-review")]
        original_review_commands::review_original,
        #[cfg(feature = "experimental-original-review")]
        original_retry_commands::list_retry_originals,
        #[cfg(feature = "experimental-original-review")]
        original_retry_commands::retry_original,
        #[cfg(feature = "experimental-original-review")]
        original_retry_commands::retry_original_moves
    ]);
    #[cfg(all(
        windows,
        not(feature = "experimental-batch"),
        feature = "experimental-iff-preview"
    ))]
    let builder = builder.invoke_handler(tauri::generate_handler![
        encoder_capability_commands::encoder_capabilities,
        encoder_capability_commands::select_encoder,
        file_details_commands::file_details,
        exr_channel_commands::exr_channels,
        saved_queue_commands::save_queue,
        results_export_commands::export_results,
        diagnostics_commands::copy_diagnostics,
        saved_queue_commands::load_queue,
        recovery_inspection::inspect_recovery_entry,
        settings_open_commands::open_settings,
        settings_open_commands::open_user_data,
        help_commands::open_help_link,
        settings_commands::bootstrap,
        settings_commands::save_settings,
        settings_import_commands::import_settings,
        settings_commands::reset_settings,
        electron_preview_commands::preview_electron_history,
        electron_preview_commands::import_previewed_electron_settings,
        drop_intake::intake_dropped_paths,
        drop_intake::cancel_intake,
        file_picker::select_files,
        file_picker::select_folder,
        thumbnail_commands::thumbnail,
        thumbnail_commands::preview_details,
        iff_preview_commands::color_previews,
        iff_preview_commands::cancel_color_previews
    ]);
    #[cfg(all(
        windows,
        feature = "experimental-batch",
        feature = "experimental-iff-preview"
    ))]
    let builder = builder.invoke_handler(tauri::generate_handler![
        encoder_capability_commands::encoder_capabilities,
        encoder_capability_commands::select_encoder,
        file_details_commands::file_details,
        exr_channel_commands::exr_channels,
        saved_queue_commands::save_queue,
        results_export_commands::export_results,
        diagnostics_commands::copy_diagnostics,
        saved_queue_commands::load_queue,
        recovery_inspection::inspect_recovery_entry,
        settings_open_commands::open_settings,
        settings_open_commands::open_user_data,
        help_commands::open_help_link,
        settings_commands::bootstrap,
        settings_commands::save_settings,
        settings_import_commands::import_settings,
        settings_commands::reset_settings,
        electron_preview_commands::preview_electron_history,
        electron_preview_commands::import_previewed_electron_settings,
        drop_intake::intake_dropped_paths,
        drop_intake::cancel_intake,
        file_picker::select_files,
        file_picker::select_folder,
        thumbnail_commands::thumbnail,
        thumbnail_commands::preview_details,
        file_picker::select_output_directory,
        #[cfg(windows)]
        file_picker::authorize_output_directory,
        #[cfg(windows)]
        file_picker::authorize_selected_input_directory,
        #[cfg(windows)]
        settings_commands::clear_previous_results,
        #[cfg(windows)]
        settings_commands::clear_archived_queues,
        #[cfg(windows)]
        settings_commands::dismiss_original_reviews,
        #[cfg(windows)]
        batch_adapter::output_publication_blocked,
        #[cfg(windows)]
        saved_for_later_commands::list_saved_for_later,
        #[cfg(windows)]
        saved_for_later_commands::save_for_later,
        #[cfg(windows)]
        saved_for_later_commands::save_queued_for_later,
        #[cfg(windows)]
        saved_for_later_commands::restore_saved_for_later,
        #[cfg(windows)]
        saved_for_later_commands::forget_saved_for_later,
        batch_adapter::restore_renderer_session,
        batch_adapter::start_batch,
        batch_adapter::cancel_batch,
        batch_adapter::cancel_background_moves,
        batch_adapter::pause_batch,
        recovery_commands::recover_queue,
        #[cfg(windows)]
        recovery_cleanup::preview_recovery_cleanup,
        #[cfg(windows)]
        recovery_cleanup::commit_recovery_cleanup,
        recovery_commands::initialize_recovery_registry,
        recovery_commands::archive_queue,
        #[cfg(windows)]
        recovery_commands::recover_archived_queue,
        #[cfg(windows)]
        recovery_archive_review::review_archived_queue,
        #[cfg(windows)]
        output_reveal_commands::reveal_output,
        #[cfg(windows)]
        output_reveal_commands::reveal_saved_output,
        #[cfg(feature = "experimental-original-review")]
        original_review_commands::review_original,
        #[cfg(feature = "experimental-original-review")]
        original_retry_commands::list_retry_originals,
        #[cfg(feature = "experimental-original-review")]
        original_retry_commands::retry_original,
        #[cfg(feature = "experimental-original-review")]
        original_retry_commands::retry_original_moves,
        iff_preview_commands::color_previews,
        iff_preview_commands::cancel_color_previews
    ]);
    builder
        .run(tauri::generate_context!())
        .expect("failed to start JXL Batch Convert");
}

#[allow(dead_code)]
mod per_file_settings;

#[allow(dead_code)]
mod mixed_output_plan;

#[cfg(windows)]
#[allow(dead_code)]
mod output_attempt_chain;

#[allow(dead_code)]
mod output_directory_grants;

#[cfg(windows)]
#[allow(dead_code)]
mod avif_executor;

#[cfg(windows)]
#[allow(dead_code)]
mod avif_batch;
