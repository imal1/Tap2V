#!/usr/bin/env python3
"""Join the feature checklist to executed test IDs, keeping manual checks separate."""
from pathlib import Path
from collections import defaultdict
import argparse
import json

CHECKLIST = Path(__file__).resolve().parents[1] / "docs/PARITY.md"

# Exact test names after dropping the test suite prefix and Rust module path.
# Prefer evidence for a specific behavior over a test for the whole platform.
CHECKS = {
    "常驻、退出、菜单栏": "background_panel_stays_hidden carbon_event_shows_hidden_panel macOS_arm64_menu_bar_application",
    "登录启动": "login_denial_keeps_startup_disabled",
    "快捷键与冲突": "carbon_event_shows_hidden_panel custom_panel_shortcuts_duplicates_scope_and_draft",
    "暂停和恢复": "pause_resume_and_private_type_filter macOS_arm64_shortcuts_metadata",
    "监听间隔": "sequential_change_count_capture async_ordered_mac_captures_refresh_after_commit "
             "slow_storage_does_not_hold_up_next_capture_or_search search_remains_available_during_blocked_capture "
             "backpressure_covers_both_accepted_jobs_and_unread_receipts",
    "声音与专注模式": "sound_preferences_and_focus_denial",
    "剪贴板和辅助功能权限": "mac_access_checks_the_intended_bundle_without_prompting "
                   "limited_full_denied_and_retargeted_access_controls denied_capture_stays_skipped_and_dvorak_events_build",
    "文本、富文本、HTML、链接": "mac_html_mixed_file_and_plain_conversion mac_rtf_preserved_and_extract_plain_text "
                     "rich_plain_text_and_mixed_files_round_trip appkit_rtf_replaces_selection_and_keeps_bold "
                     "appkit_plain_paste_strips_font_traits appkit_html_inserts_chinese_emoji_and_bold "
                     "cross_process_appkit_rtf_replaces_selection_and_keeps_bold "
                     "cross_process_appkit_plain_paste_strips_font_traits "
                     "cross_process_appkit_html_inserts_chinese_emoji_and_bold",
    "图像、PDF、文件、多种内容": "mac_pdf_first_page_preview_and_preserve mac_multifile_paths_in_order "
                       "appkit_file_url_consumer_keeps_order cross_process_appkit_file_url_consumer_keeps_order "
                       "html_rtf_multifile_unicode_and_multiframe_attachment_match_on_all_peers",
    "聚合多文件": "group_files_retains_individual_formats_order_and_checks_the_complete_selection "
             "local_hex_display_and_split_file_capture",
    "颜色识别": "hex_classification_is_local_respects_native_colors_and_survives_reindex "
            "local_hex_display_and_split_file_capture",
    "链接标题": "mac_offline_title_policy_and_extraction title_http_response_filter title_redirect_not_followed "
            "title_range_with_0_trailing_utf8_bytes title_range_with_1_trailing_utf8_bytes "
            "title_range_with_2_trailing_utf8_bytes title_range_with_3_trailing_utf8_bytes",
    "去重和清理": "dedup_reorders_without_losing_title_and_survives_restart lists_retention_smart_filters_and_undo "
             "repeated_offline_copies_preserve_distinct_titles_and_list_membership",
    "存储与故障恢复": "committed_wal_survives_process_exit_without_drop blobs_backup_deletion_and_recovery "
               "recopy_repairs_truncated_or_changed_attachment_and_preserves_collection "
               "failed_attachment_install_does_not_leave_a_partial_file_or_commit "
               "process_exit_after_insert_does_not_publish_a_partial_attachment "
               "interrupted_attachment_write_removes_its_temporary_file "
               "full_database_keeps_revision_and_index_until_the_user_can_retry "
               "full_receiver_rolls_back_the_entire_batch_and_peer_cursor "
               "snapshot_survives_background_checkpoint_and_continuous_peer_writes "
               "only_busy_mac_checkpoints_yield_their_immediate_retry "
               "ordered_shutdown_drains_pending_writes_and_preserves_deduplication",
    "保持运行与异常退出": "throttles_repeated_crashes_and_low_resources kernel_exit_filter_respects_user_termination "
                 "clean_exit_and_damaged_file_fail_closed recovery_register_and_stop_private_helper",
    "语言、外观、布局": "theme_language_layout_deep_link_and_category mac-list_metal_readback mac-grid_metal_readback "
                "mac-english_metal_readback main_panel_display_mode_toggles_and_persists "
                "capture_frame_only_while_visible_and_opted_in "
                "capture_respects_occlusion_window_order_and_display_rate",
    "位置和置顶": "independent_pinned_window mac_cursor_menu_saved_and_disconnected_monitor_geometry",
    "重开状态": "panel_reopen_policy_preserves_selection_and_scroll",
    "搜索和输入": "ime_composition_and_multiterm_search signature_prefilter_matches_exact_unicode_search_after_edits "
             "appkit_marked_text_candidate_rect_utf16_and_commit only_committed_chinese_text_stored",
    "导航": "vim_rows_lists_and_search_input_priority mac_dvorak_and_us_command_key_layouts",
    "快速粘贴": "paste_moves_only_after_matching_dispatch mac_late_paste_rejects_replaced_generation "
            "mac_paste_waits_for_target_and_stops_on_timeout_or_focus_change",
    "多选与合并": "numbered_pastes_span_clips_and_keep_blank_lines_and_decimals "
             "mac_multifile_paths_in_order add_selection_to_new_list",
    "预览与编辑": "multiline_editor_rename_and_rewrite mac-preview_metal_readback mac-draft_metal_readback "
               "draft_escape_cancel_quit_find_and_follow draft_private_save_error_keeps_text_and_cancels_navigation "
               "draft_title_save_and_resume_and_body_close draft_keep_image_crop_and_markup "
               "draft_preserved_on_share_and_background_copy file_drop_during_draft_confirmation_and_import "
               "unchanged_editor_preserves_rich_bytes_and_version competing_edit_retains_unsaved_draft "
               "android_unsaved_back_preserves_draft ios_unsaved_back_preserves_replaced_draft",
    "正文编辑工具": "gpui_wrap_resize_unicode_graphemes_and_large_paragraph find_replace_preserves_draft_undo_redo "
              "case_changes_handle_expanding_unicode_and_grapheme_selections "
              "empty_pattern_and_large_expansion_do_not_mutate_the_document",
    "macOS 系统文字工具": "appkit_spelling_and_replacement_request_leave_draft_intact "
                    "editing_composing_and_undoing_discard_late_spelling_results "
                    "suggestions_map_utf16_to_selected_fragment_and_share_the_undo_chain",
    "图像工具": "image_annotation_in_cropped_pixel_coordinates png_clipboard_crop_label_and_persist "
            "reverse_drag_crop_and_clip_overlay_then_undo",
    "保存、分享和拖放": "saving_a_clip_replaces_the_link_and_keeps_the_target_intact "
                "inspect_drop_preflight_and_private_formats",
    "历史删除": "bulk_delete_and_undo_restore_list background_bulk_delete_pause_capture_and_undo "
            "clear_history_includes_accepted_copies_but_preserves_later_copies "
            "batch_undo_works_on_streaming_connection_and_rechecks_privacy",
    "普通列表": "reorder_tabs_and_restore_copy_order add_selection_to_new_list "
            "time_sort_retains_unknown_members_and_uses_stable_copy_order",
    "智能列表": "smart_list_copy_to_private_board_and_inspect inspect_copy_and_edit_existing_condition "
            "ordinary_list_order_and_smart_query_match_on_all_peers "
            "broad_regex_scan_preserves_order_and_rechecks_replaced_rows "
            "smart_search_tracks_new_rows_reordering_external_edits_and_undo",
    "动态日期": "calendar_uses_local_midnights_across_offset_changes relative_smart_dates_do_not_reuse_yesterdays_membership",
    "应用选择": "custom_source_rule_rename_disable_remove",
    "内容排除": "filename_globs_are_anchored_literal_and_unicode_aware reject_sensitive_blank_oversized_and_specific_directories "
            "custom_source_rule_rename_disable_remove two_live_connections_observe_policy_changes_both_ways "
            "unchanged_policy_reuses_patterns_and_invalid_update_keeps_protections",
    "预设和快速排除": "filename_rule_preset_save_and_delete custom_source_rule_rename_disable_remove",
    "敏感、空白和大内容": "private_metadata_is_checked_before_reading_data reject_sensitive_blank_oversized_and_specific_directories "
                 "excel_reduction_checks_hidden_formats_before_stripping restricted_backlog_not_sent_over_either_transport "
                 "recheck_exclusions_at_commit_after_queueing",
    "恢复密钥保护": "recovery_key_in_alternate_bytes_stays_out_of_storage_and_sync "
              "recovery_key_in_record_metadata_is_filtered_before_publication "
              "recovery_key_from_an_old_payload_is_not_republished "
              "each_peer_rejects_recovery_keys_in_binary_utf16_and_list_metadata "
              "alternate_html_with_recovery_key_excluded_after_consent",
    "测试和迁移规则": "rules_import_requires_policy_and_preserves_all_settings "
               "recovery_key_does_not_enter_exclusions_or_rule_exports",
    "剪贴板查看器": "inspector_preserves_individual_items_and_exact_bytes inspect_as_plist_and_switch_back_to_hex "
              "mac_inert_property_list_inspection",
    "历史备份": "streamed_backup_rolls_back_bad_tail_and_removes_orphan_attachments "
            "background_restore_buffers_and_filters_new_copies",
    "数据库管理": "reports_omit_data_and_repair_does_not_drop_in_flight_members example_clips_and_lists_preserve_user_edits",
    "重置本机数据库": "local_reset_is_atomic_private_and_visible_across_connections "
               "reset_rejects_active_sync_malformed_settings_and_outstanding_undo "
               "local_reset_cancel_sync_guard_and_new_capture",
    "诊断和日志": "allowlisted_diagnostics reports_omit_data_and_repair_does_not_drop_in_flight_members",
    "条目深链接": "initial_page_capture_and_deferred_deep_link XCTest_deep_link_selects_both_rows "
             "deep_link_selects_requested_row_without_history_changes",
    "局域网配对": "pairing_codes_require_private_network_and_different_key unpaired_connection_is_rejected "
             "services_notify_foreground_retry_offline_and_replicate_both_directions "
             "durable_ack_and_reconnect_deletion all_six_links_converge_after_host_reconnect "
             "lan_confirmation_after_cursor_rejected loopback_does_not_claim_physical_network",
    "冲突和删除": "concurrent_title_updates_keep_the_highest_version_on_every_peer offline_tombstone_and_list_cleanup_replicated "
             "cloud_replacements_with_the_same_timestamp_propagate_edits_and_deletions "
             "forced_replay_is_idempotent_and_never_revives_deleted_records stale_drafts_do_not_revert_edits_or_resurrect_deletions",
    "iCloud": "cloud_ciphertext_roundtrip_and_wrong_key recovery_key_mismatch_cannot_publish_or_advance_cursor "
              "competing_initializer_cannot_replace_an_existing_marker "
              "signed_cloud_uses_only_tap2v_container_and_documents extensions_have_no_cloud_scope "
              "cloud_wildcards_not_copied_to_application no_cloud_scope_for_other_container "
              "iOS_device_Tap2V_signed_cloud_scope iOS_device_Keyboard_signed_cloud_scope "
              "local_change_wakes_cloud_worker_and_downloads_are_not_echoed",
    "云端异常恢复": "cloud_authorization_requires_the_same_nonempty_identity "
              "deleted_cloud_store_waits_for_explicit_republish_across_launches",
    "Windows x64": "windows_mock_clipboard_obeys_generation_and_denies_paste "
                   "clipboard_html_counts_bytes_not_characters invalid_and_reassigned_targets_are_rejected "
                   "repaint_only_visible_panel",
    "iOS arm64": "app_group_container XCTest_testShareConfirm XCTest_keyboard_insert_refresh_backspace "
                 "restarted_process_has_group_store_open text_survives_restart keyboard_host_installed_before_settings "
                 "iOS_simulator_Keyboard_signed_application_group iOS_simulator_Share_signed_application_group "
                 "bundle_suffix_match_rejected extension_on_different_team_rejected expired_profile_rejected "
                 "XCTest_chinese_pinyin_keyboard_candidate multiple_file_urls_in_order",
    "Android arm64": "installed_apk_matches_signed_artifact main_window_protected share_requires_confirmation "
                     "android_first_and_fifth_selected_in_88px_rows android_first_and_fifth_selected_in_124px_rows "
                     "share_png_with_read_grant crop_and_mark_with_touch_input",
    "移动行为": "keyboard_respects_manual_order_smart_filters_and_compact_mode keyboard_does_not_request_full_access "
            "XCTest_keyboard_insert_refresh_backspace keyboard_insert_multiline_and_save",
    "分发": "macos-arm64_extracted_signature_and_permissions macos-x86_64_extracted_signature_and_permissions "
          "ios-device-arm64_extracted_signature_and_permissions ios-simulator-arm64_extracted_signature_and_permissions "
          "Windows_x64_signature_single_executable_without_Wine_runtime Android_arm64_signature_and_alignment "
          "macos-arm64/Tap2V.app_no_local_build_paths macos-x86_64/Tap2V.app_no_local_build_paths "
          "ios-device-arm64/Tap2V.app_no_local_build_paths ios-simulator-arm64/Tap2V.app_no_local_build_paths "
          "Windows_x64_no_local_build_paths Android_arm64_no_local_build_paths Android_arm64_16k_elf_load_segments",
}


def join(document, results):
    by_id = defaultdict(list)
    for test in results:
        by_id[test["name"].rsplit(" · ", 1)[-1].rsplit("::", 1)[-1]].append(test)
    data = []
    section = ""
    for number, line in enumerate(document.splitlines(), 1):
        if line.startswith("## "):
            section = line[3:]
        if not line.startswith("| ") or line.startswith(("| 核对项 ", "| 环境 ", "| --- ")):
            continue
        title, feature, note = [c.strip() for c in line.strip("|").split("|")]
        required = CHECKS[title].split()
        cases = [case for key in required for case in by_id[key]]
        missing = [key for key in required if not by_id[key]]
        failed = any(case["status"] == "failed" for case in cases)
        incomplete = missing or any(case["status"] != "passed" for case in cases)
        status = "failed" if failed else "untested" if incomplete else "passed"
        data.append(dict(name=title, section=section, line=number, feature=feature, note=note,
                         subchecks=status, tests=cases, missing=missing))
    if list(CHECKS) != [item["name"] for item in data]:
        raise ValueError("Checklist and evidence mapping differ")
    return data


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path, help="Report directory containing tests.json")
    args = parser.parse_args()
    data = join(CHECKLIST.read_text(encoding="utf-8"),
                json.loads((args.directory / "tests.json").read_text(encoding="utf-8")))
    output = args.directory / "parity.json"
    output.write_text(json.dumps(data, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    incomplete = [item for item in data if item["subchecks"] != "passed"]
    print(f"{len(data)} checklist entries, {len(incomplete)} with missing or unsuccessful linked tests")
    for entry in incomplete:
        print(entry["name"], *entry["missing"])
    return int(bool(incomplete))


if __name__ == "__main__":
    raise SystemExit(main())
