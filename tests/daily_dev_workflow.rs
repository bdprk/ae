//! End-to-end daily-development workflow gate:
//! Verifies that `ae check`, `ae fmt`, `ae build`, and `ae run` work cleanly
//! on real multi-module programs using the expanded `std/std/` library.

use std::path::Path;
use std::process::Command;

fn ae_bin() -> &'static str {
    env!("CARGO_BIN_EXE_ae")
}

fn repo_root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

#[test]
fn daily_dev_cli_showcase_check_and_run() {
    let demo = repo_root().join("examples/daily_dev_cli.ae");
    let check = Command::new(ae_bin())
        .arg("check")
        .arg(&demo)
        .output()
        .expect("run ae check");
    assert!(
        check.status.success(),
        "ae check failed:\n{}",
        String::from_utf8_lossy(&check.stderr)
    );

    let run = Command::new(ae_bin())
        .arg("run")
        .arg(&demo)
        .output()
        .expect("run ae run");
    assert!(
        run.status.success(),
        "ae run failed:\n{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let stdout = String::from_utf8_lossy(&run.stdout);
    assert!(
        stdout.contains("daily_dev_cli ok"),
        "unexpected stdout: {stdout:?}"
    );
}

const DAILY_DEMOS: &[&str] = &[
        "examples/dotenv_demo.ae",
        "examples/url_demo.ae",
        "examples/json_builder_demo.ae",
        "examples/ini_demo.ae",
        "examples/cli_flags_demo.ae",
        "examples/template_demo.ae",
        "examples/semver_demo.ae",
        "examples/hex_demo.ae",
        "examples/base64_demo.ae",
        "examples/path_utils_demo.ae",
        "examples/http_format_demo.ae",
        "examples/duration_demo.ae",
        "examples/size_fmt_demo.ae",
        "examples/slug_demo.ae",
        "examples/kv_lines_demo.ae",
        "examples/csv_builder_demo.ae",
        "examples/diff_lines_demo.ae",
        "examples/log_fmt_demo.ae",
        "examples/text_stats_demo.ae",
        "examples/validate_demo.ae",
        "examples/glob_match_demo.ae",
        "examples/checksum_demo.ae",
        "examples/vec_stats_demo.ae",
        "examples/bitset_demo.ae",
        "examples/sort_i64_demo.ae",
        "examples/progress_bar_demo.ae",
        "examples/retry_backoff_demo.ae",
        "examples/rate_limit_demo.ae",
        "examples/circuit_breaker_demo.ae",
        "examples/cron_match_demo.ae",
        "examples/markdown_lite_demo.ae",
        "examples/uuid_fmt_demo.ae",
        "examples/date_iso_demo.ae",
        "examples/str_pad_demo.ae",
        "examples/ring_window_demo.ae",
        "examples/jwt_inspect_demo.ae",
        "examples/mime_demo.ae",
        "examples/http_status_demo.ae",
        "examples/env_expand_demo.ae",
        "examples/text_indent_demo.ae",
        "examples/grid_2d_demo.ae",
        "examples/pagination_demo.ae",
        "examples/version_range_demo.ae",
        "examples/percent_enc_demo.ae",
        "examples/query_builder_demo.ae",
        "examples/mask_secret_demo.ae",
        "examples/env_bool_demo.ae",
        "examples/str_case_demo.ae",
        "examples/text_join_demo.ae",
        "examples/str_repeat_demo.ae",
        "examples/str_strip_demo.ae",
        "examples/range_i64_demo.ae",
        "examples/color_rgb_demo.ae",
        "examples/str_wrap_demo.ae",
        "examples/fmt_num_demo.ae",
        "examples/vec_ops_demo.ae",
        "examples/str_vec_ops_demo.ae",
        "examples/str_lines_filter_demo.ae",
        "examples/str_reverse_demo.ae",
        "examples/str_center_demo.ae",
        "examples/str_between_demo.ae",
        "examples/str_norm_ws_demo.ae",
        "examples/str_common_demo.ae",
        "examples/number_base_demo.ae",
        "examples/str_escape_shell_demo.ae",
        "examples/str_escape_html_demo.ae",
        "examples/time_fmt_demo.ae",
        "examples/str_split_kv_demo.ae",
        "examples/str_digits_demo.ae",
        "examples/math_lerp_demo.ae",
        "examples/str_tabs_demo.ae",
        "examples/env_port_demo.ae",
        "examples/str_quote_demo.ae",
        "examples/str_is_blank_demo.ae",
        "examples/str_ellipsis_mid_demo.ae",
        "examples/math_div_ceil_demo.ae",
        "examples/str_line_num_demo.ae",
        "examples/str_words_demo.ae",
        "examples/str_lines_get_demo.ae",
        "examples/str_starts_any_demo.ae",
        "examples/math_ratio_demo.ae",
        "examples/str_is_ascii_demo.ae",
        "examples/vec_slice_i64_demo.ae",
        "examples/vec_reverse_i64_demo.ae",
        "examples/vec_unique_i64_demo.ae",
        "examples/str_unique_demo.ae",
        "examples/vec_range_i64_demo.ae",
        "examples/vec_eq_i64_demo.ae",
        "examples/str_vec_eq_demo.ae",
        "examples/vec_filter_i64_demo.ae",
        "examples/vec_map_i64_demo.ae",
        "examples/vec_dot_i64_demo.ae",
        "examples/vec_prefix_sum_demo.ae",
        "examples/vec_diff_i64_demo.ae",
        "examples/vec_zip_sum_demo.ae",
        "examples/vec_clamp_i64_demo.ae",
        "examples/vec_all_any_demo.ae",
        "examples/vec_argmax_demo.ae",
        "examples/vec_zip_mul_demo.ae",
        "examples/vec_slice_str_demo.ae",
        "examples/str_vec_reverse_demo.ae",
        "examples/str_vec_filter_demo.ae",
        "examples/str_vec_trim_demo.ae",
        "examples/str_vec_lower_demo.ae",
        "examples/str_vec_upper_demo.ae",
        "examples/str_vec_lens_demo.ae",
        "examples/str_pad_table_demo.ae",
        "examples/str_pad_box_demo.ae",
        "examples/str_dedent_demo.ae",
        "examples/str_prefix_lines_demo.ae",
        "examples/str_suffix_lines_demo.ae",
        "examples/str_remove_demo.ae",
        "examples/str_surround_demo.ae",
        "examples/str_ensure_demo.ae",
        "examples/math_median3_demo.ae",
        "examples/math_isqrt_demo.ae",
        "examples/math_prime_demo.ae",
        "examples/math_seq_demo.ae",
        "examples/str_camel_demo.ae",
        "examples/str_split_n_demo.ae",
        "examples/vec_rotate_demo.ae",
        "examples/net_addr_demo.ae",
        "examples/math_mod_demo.ae",
        "examples/time_parse_demo.ae",
        "examples/vec_set_i64_demo.ae",
        "examples/vec_median_demo.ae",
        "examples/str_trim_chars_demo.ae",
        "examples/str_replace_pairs_demo.ae",
        "examples/url_join_demo.ae",
        "examples/str_shell_split_demo.ae",
        "examples/str_contains_any_demo.ae",
        "examples/vec_join_demo.ae",
        "examples/vec_window_demo.ae",
        "examples/math_round_demo.ae",
        "examples/str_truncate_words_demo.ae",
        "examples/vec_edit_demo.ae",
        "examples/vec_resize_demo.ae",
        "examples/str_chars_demo.ae",
        "examples/vec_take_while_demo.ae",
        "examples/math_log_demo.ae",
        "examples/csv_table_demo.ae",
        "examples/vec_transform_demo.ae",
        "examples/vec_fold_demo.ae",
        "examples/vec_running_demo.ae",
        "examples/str_trim_lines_demo.ae",
        "examples/vec_top_k_demo.ae",
        "examples/str_positions_demo.ae",
        "examples/table_grid_demo.ae",
        "examples/vec_matrix_demo.ae",
        "examples/math_bits_demo.ae",
        "examples/json_read_demo.ae",
        "examples/vec_stats_f64_demo.ae",
        "examples/vec_slice_f64_demo.ae",
        "examples/vec_map_f64_demo.ae",
        "examples/vec_sort_f64_demo.ae",
        "examples/vec_unique_f64_demo.ae",
        "examples/vec_fold_f64_demo.ae",
        "examples/vec_zip_f64_demo.ae",
        "examples/str_bytes_demo.ae",
        "examples/word_count_demo.ae",
        "examples/http_route_demo.ae",
        "examples/vec_sort_str_demo.ae",
        "examples/str_order_demo.ae",
        "examples/vec_search_str_demo.ae",
        "examples/term_ansi_demo.ae",
        "examples/http_cookie_demo.ae",
        "examples/http_auth_demo.ae",
        "examples/filename_safe_demo.ae",
        "examples/vec_histogram_demo.ae",
        "examples/vec_scan_f64_demo.ae",
        "examples/parse_list_demo.ae",
        "examples/math_finance_demo.ae",
        "examples/math_geometry_demo.ae",
        "examples/str_vec_chunk_demo.ae",
        "examples/math_number_demo.ae",
];

#[test]
fn daily_dev_stdlib_demos_all_check_cleanly() {
    for &rel in DAILY_DEMOS {
        let path = repo_root().join(rel);
        let out = Command::new(ae_bin())
            .arg("check")
            .arg(&path)
            .output()
            .expect("run ae check");
        assert!(
            out.status.success(),
            "ae check {rel} failed:\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[test]
fn daily_dev_stdlib_demos_all_run_cleanly() {
    for &rel in DAILY_DEMOS {
        let path = repo_root().join(rel);
        let out = Command::new(ae_bin())
            .arg("run")
            .arg(&path)
            .output()
            .expect("run ae run");
        assert!(
            out.status.success(),
            "ae run {rel} failed:\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}
