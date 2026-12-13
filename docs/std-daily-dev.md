# AE Daily Development Standard Library Reference

Pure AE modules in `std/std/` verified by `tests/daily_dev_workflow.rs` and `tests/pure_route_coverage.rs`.

| Module | Key Functions | Demo |
|---|---|---|
| `std/std/dotenv.ae` | `dotenv_get`, `dotenv_get_or`, `dotenv_unquote` | `examples/dotenv_demo.ae` |
| `std/std/url.ae` | `url_scheme`, `url_authority`, `url_path`, `url_query`, `url_query_get`, `url_query_get_or`, `url_host`, `url_port`, `url_origin`, `url_is_https`, `url_without_query` | `examples/url_demo.ae` |
| `std/std/json_builder.ae` | `json_escape`, `json_quote`, `json_kv_str`, `json_kv_bool`, `json_kv_i64`, `json_kv_f64`, `json_object`, `json_array` | `examples/json_builder_demo.ae` |
| `std/std/ini.ae` | `ini_get`, `ini_get_or` | `examples/ini_demo.ae` |
| `std/std/cli_flags.ae` | `has_flag`, `flag_value`, `flag_value_or` | `examples/cli_flags_demo.ae` |
| `std/std/template.ae` | `render_var`, `render_pairs` | `examples/template_demo.ae` |
| `std/std/semver.ae` | `SemVer`, `semver_parse`, `semver_cmp`, `semver_valid`, `semver_major`, `semver_minor`, `semver_patch`, `semver_to_string` | `examples/semver_demo.ae` |
| `std/std/hex.ae` | `i64_to_hex`, `hex_nibble`, `hex_to_i64`, `hex_encode`, `hex_decode` | `examples/hex_demo.ae` |
| `std/std/base64.ae` | `base64_encode`, `base64_decode`, `base64url_encode`, `base64url_decode` | `examples/base64_demo.ae` |
| `std/std/path_utils.ae` | `join_clean`, `path_basename`, `path_dirname`, `path_ext` | `examples/path_utils_demo.ae` |
| `std/std/http_format.ae` | `http_build_request`, `http_build_request_with_headers`, `http_status_code`, `http_header_get`, `http_header_get_ignore_case` | `examples/http_format_demo.ae` |
| `std/std/duration.ae` | `parse_duration_ms`, `parse_duration_ms_or`, `format_duration_ms` | `examples/duration_demo.ae` |
| `std/std/size_fmt.ae` | `parse_byte_size`, `parse_byte_size_or`, `format_byte_size` | `examples/size_fmt_demo.ae` |
| `std/std/slug.ae` | `slugify` | `examples/slug_demo.ae` |
| `std/std/kv_lines.ae` | `kv_serialize`, `kv_count` | `examples/kv_lines_demo.ae` |
| `std/std/assert_utils.ae` | `assert_eq_i64`, `assert_eq_str`, `assert_contains` | `examples/daily_dev_cli.ae` |
| `std/std/math_utils.ae` | `abs_i64`, `clamp_i64`, `gcd_i64`, `lcm_i64`, `pow_i64` | `examples/daily_dev_cli.ae` |
| `std/std/table.ae` | `pad_right`, `format_kv_row`, `format_grid_table` | `examples/daily_dev_cli.ae` |
| `std/std/csv_builder.ae` | `csv_escape_field`, `csv_format_row` | `examples/csv_builder_demo.ae` |
| `std/std/diff_lines.ae` | `first_diff_line`, `count_diff_lines` | `examples/diff_lines_demo.ae` |
| `std/std/log_fmt.ae` | `format_log`, `log_info_line`, `log_error_line`, `log_warn_line`, `log_debug_line` | `examples/log_fmt_demo.ae` |
| `std/std/text_stats.ae` | `count_words`, `count_occurrences` | `examples/text_stats_demo.ae` |
| `std/std/validate.ae` | `is_digits_only`, `is_ascii_ident`, `is_ipv4` | `examples/validate_demo.ae` |
| `std/std/glob_match.ae` | `glob_match` | `examples/glob_match_demo.ae` |
| `std/std/checksum.ae` | `adler32`, `hash_str_31`, `fnv1a32` | `examples/checksum_demo.ae` |
| `std/std/vec_stats.ae` | `vec_sum`, `vec_min`, `vec_max`, `vec_mean`, `vec_mode_i64`, `vec_spread_i64`, `vec_sum_abs_i64` | `examples/vec_stats_demo.ae` |
| `std/std/bitset.ae` | `bitset_has`, `bitset_set`, `bitset_clear`, `bitset_count`, `bitset_toggle`, `bitset_union`, `bitset_intersection` | `examples/bitset_demo.ae` |
| `std/std/sort_i64.ae` | `is_sorted_i64`, `binary_search_i64`, `lower_bound_i64`, `upper_bound_i64`, `count_in_sorted_i64`, `sort_i64_copy` | `examples/sort_i64_demo.ae` |
| `std/std/progress_bar.ae` | `format_progress_bar` | `examples/progress_bar_demo.ae` |
| `std/std/retry_backoff.ae` | `backoff_ms`, `should_retry` | `examples/retry_backoff_demo.ae` |
| `std/std/rate_limit.ae` | `TokenBucket`, `bucket_new`, `bucket_refill`, `bucket_can_take`, `bucket_take` | `examples/rate_limit_demo.ae` |
| `std/std/circuit_breaker.ae` | `CircuitBreaker`, `cb_new`, `cb_allow`, `cb_on_success`, `cb_on_failure` | `examples/circuit_breaker_demo.ae` |
| `std/std/cron_match.ae` | `cron_field_matches` | `examples/cron_match_demo.ae` |
| `std/std/markdown_lite.ae` | `md_heading`, `md_bullet`, `md_link`, `md_code_block`, `md_bold`, `md_italic`, `md_code_inline` | `examples/markdown_lite_demo.ae` |
| `std/std/uuid_fmt.ae` | `is_uuid_format`, `uuid_compact`, `uuid_is_lowercase` | `examples/uuid_fmt_demo.ae` |
| `std/std/date_iso.ae` | `DateIso`, `is_leap_year`, `days_in_month`, `is_valid_iso_date`, `date_iso_parse`, `date_iso_valid`, `date_iso_format`, `date_iso_diff_days`, `day_of_year`, `day_of_week` | `examples/date_iso_demo.ae` |
| `std/std/str_pad.ae` | `pad_left`, `truncate_ellipsis` | `examples/str_pad_demo.ae` |
| `std/std/ring_window.ae` | `trailing_sum`, `trailing_avg` | `examples/ring_window_demo.ae` |
| `std/std/jwt_inspect.ae` | `is_jwt_shape`, `jwt_segment`, `jwt_header`, `jwt_payload` | `examples/jwt_inspect_demo.ae` |
| `std/std/mime.ae` | `mime_from_path` | `examples/mime_demo.ae` |
| `std/std/http_status.ae` | `http_reason_phrase`, `http_is_success`, `http_is_client_error`, `http_is_server_error`, `http_is_informational`, `http_is_redirect`, `http_status_class` | `examples/http_status_demo.ae` |
| `std/std/env_expand.ae` | `expand_braced_vars` | `examples/env_expand_demo.ae` |
| `std/std/text_indent.ae` | `indent_lines` | `examples/text_indent_demo.ae` |
| `std/std/grid_2d.ae` | `Grid2D`, `grid_new`, `grid_in_bounds`, `grid_index`, `grid_len` | `examples/grid_2d_demo.ae` |
| `std/std/pagination.ae` | `PageInfo`, `paginate`, `page_has_next`, `page_has_prev` | `examples/pagination_demo.ae` |
| `std/std/version_range.ae` | `semver_satisfies` | `examples/version_range_demo.ae` |
| `std/std/percent_enc.ae` | `url_encode_component`, `url_decode_component` | `examples/percent_enc_demo.ae` |
| `std/std/query_builder.ae` | `query_append`, `url_with_query`, `url_query_set` | `examples/query_builder_demo.ae` |
| `std/std/mask_secret.ae` | `mask_secret` | `examples/mask_secret_demo.ae` |
| `std/std/env_bool.ae` | `parse_bool`, `parse_bool_or` | `examples/env_bool_demo.ae` |
| `std/std/str_case.ae` | `to_ascii_lower`, `to_ascii_upper`, `snake_to_kebab`, `kebab_to_snake`, `capitalize_ascii`, `to_title_case_ascii`, `swap_ascii_case` | `examples/str_case_demo.ae` |
| `std/std/text_join.ae` | `join_with`, `join_lines` | `examples/text_join_demo.ae` |
| `std/std/str_repeat.ae` | `repeat_str`, `hr_line` | `examples/str_repeat_demo.ae` |
| `std/std/str_strip.ae` | `strip_prefix_once`, `strip_suffix_once` | `examples/str_strip_demo.ae` |
| `std/std/range_i64.ae` | `RangeI64`, `range_new`, `range_len`, `range_contains`, `range_overlaps`, `range_intersect`, `range_shift`, `range_union` | `examples/range_i64_demo.ae` |
| `std/std/color_rgb.ae` | `Rgb`, `rgb_new`, `rgb_to_hex`, `rgb_luminance` | `examples/color_rgb_demo.ae` |
| `std/std/str_wrap.ae` | `wrap_words` | `examples/str_wrap_demo.ae` |
| `std/std/fmt_num.ae` | `format_thousands`, `format_pct`, `format_ordinal_i64` | `examples/fmt_num_demo.ae` |
| `std/std/vec_ops.ae` | `vec_index_of_i64`, `vec_contains_i64`, `vec_count_i64`, `vec_remove_value_i64`, `vec_replace_value_i64` | `examples/vec_ops_demo.ae` |
| `std/std/str_vec_ops.ae` | `str_vec_index_of`, `str_vec_contains`, `str_vec_count`, `str_vec_remove_value`, `str_vec_replace_value` | `examples/str_vec_ops_demo.ae` |
| `std/std/str_lines_filter.ae` | `filter_lines_containing`, `count_non_empty_lines` | `examples/str_lines_filter_demo.ae` |
| `std/std/str_reverse.ae` | `reverse_ascii`, `is_palindrome_ascii` | `examples/str_reverse_demo.ae` |
| `std/std/str_center.ae` | `pad_center` | `examples/str_center_demo.ae` |
| `std/std/str_between.ae` | `str_between` | `examples/str_between_demo.ae` |
| `std/std/str_norm_ws.ae` | `collapse_whitespace` | `examples/str_norm_ws_demo.ae` |
| `std/std/str_common.ae` | `common_prefix`, `common_suffix` | `examples/str_common_demo.ae` |
| `std/std/number_base.ae` | `i64_to_binary`, `i64_to_octal` | `examples/number_base_demo.ae` |
| `std/std/str_escape_shell.ae` | `shell_quote_posix`, `shell_join_posix` | `examples/str_escape_shell_demo.ae` |
| `std/std/str_escape_html.ae` | `html_escape`, `html_unescape` | `examples/str_escape_html_demo.ae` |
| `std/std/time_fmt.ae` | `format_hms` | `examples/time_fmt_demo.ae` |
| `std/std/str_split_kv.ae` | `kv_key`, `kv_val` | `examples/str_split_kv_demo.ae` |
| `std/std/str_digits.ae` | `extract_digits` | `examples/str_digits_demo.ae` |
| `std/std/math_lerp.ae` | `sign_i64`, `lerp_i64` | `examples/math_lerp_demo.ae` |
| `std/std/str_tabs.ae` | `expand_tabs` | `examples/str_tabs_demo.ae` |
| `std/std/env_port.ae` | `is_valid_port`, `parse_port_or` | `examples/env_port_demo.ae` |
| `std/std/str_quote.ae` | `quote_double`, `unquote_matching` | `examples/str_quote_demo.ae` |
| `std/std/str_is_blank.ae` | `is_blank`, `default_if_blank` | `examples/str_is_blank_demo.ae` |
| `std/std/str_ellipsis_mid.ae` | `truncate_middle` | `examples/str_ellipsis_mid_demo.ae` |
| `std/std/math_div_ceil.ae` | `div_ceil_i64`, `is_power_of_two_i64` | `examples/math_div_ceil_demo.ae` |
| `std/std/str_line_num.ae` | `number_lines` | `examples/str_line_num_demo.ae` |
| `std/std/str_words.ae` | `first_word`, `last_word` | `examples/str_words_demo.ae` |
| `std/std/str_lines_get.ae` | `count_lines`, `get_line` | `examples/str_lines_get_demo.ae` |
| `std/std/str_starts_any.ae` | `starts_with_any`, `ends_with_any`, `starts_with_all`, `ends_with_all` | `examples/str_starts_any_demo.ae` |
| `std/std/math_ratio.ae` | `percent_of`, `ratio_scale` | `examples/math_ratio_demo.ae` |
| `std/std/str_is_ascii.ae` | `is_ascii_only`, `is_printable_ascii` | `examples/str_is_ascii_demo.ae` |
| `std/std/vec_slice_i64.ae` | `vec_take_i64`, `vec_skip_i64` | `examples/vec_slice_i64_demo.ae` |
| `std/std/vec_reverse_i64.ae` | `vec_reverse_i64`, `vec_concat_i64` | `examples/vec_reverse_i64_demo.ae` |
| `std/std/vec_unique_i64.ae` | `vec_dedup_adjacent_i64`, `vec_unique_i64` | `examples/vec_unique_i64_demo.ae` |
| `std/std/str_unique.ae` | `str_vec_unique` | `examples/str_unique_demo.ae` |
| `std/std/vec_range_i64.ae` | `vec_range_i64`, `vec_repeat_i64` | `examples/vec_range_i64_demo.ae` |
| `std/std/vec_eq_i64.ae` | `vec_eq_i64` | `examples/vec_eq_i64_demo.ae` |
| `std/std/str_vec_eq.ae` | `str_vec_eq` | `examples/str_vec_eq_demo.ae` |
| `std/std/vec_filter_i64.ae` | `vec_filter_gt`, `vec_filter_lt` | `examples/vec_filter_i64_demo.ae` |
| `std/std/vec_map_i64.ae` | `vec_scale_i64`, `vec_offset_i64` | `examples/vec_map_i64_demo.ae` |
| `std/std/vec_dot_i64.ae` | `vec_dot_i64` | `examples/vec_dot_i64_demo.ae` |
| `std/std/vec_prefix_sum.ae` | `vec_prefix_sum_i64` | `examples/vec_prefix_sum_demo.ae` |
| `std/std/vec_diff_i64.ae` | `vec_deltas_i64` | `examples/vec_diff_i64_demo.ae` |
| `std/std/vec_zip_sum.ae` | `vec_add_i64` | `examples/vec_zip_sum_demo.ae` |
| `std/std/vec_clamp_i64.ae` | `vec_clamp_i64` | `examples/vec_clamp_i64_demo.ae` |
| `std/std/vec_all_any.ae` | `vec_all_pos_i64`, `vec_any_zero_i64` | `examples/vec_all_any_demo.ae` |
| `std/std/vec_argmax.ae` | `vec_argmax_i64`, `vec_argmin_i64` | `examples/vec_argmax_demo.ae` |
| `std/std/vec_zip_mul.ae` | `vec_mul_i64` | `examples/vec_zip_mul_demo.ae` |
| `std/std/vec_slice_str.ae` | `str_vec_take`, `str_vec_skip` | `examples/vec_slice_str_demo.ae` |
| `std/std/str_vec_reverse.ae` | `str_vec_reverse`, `str_vec_concat` | `examples/str_vec_reverse_demo.ae` |
| `std/std/str_vec_filter.ae` | `str_vec_non_blank`, `str_vec_with_prefix` | `examples/str_vec_filter_demo.ae` |
| `std/std/str_vec_trim.ae` | `str_vec_trim_all` | `examples/str_vec_trim_demo.ae` |
| `std/std/str_vec_lower.ae` | `str_vec_to_lower` | `examples/str_vec_lower_demo.ae` |
| `std/std/str_vec_upper.ae` | `str_vec_to_upper` | `examples/str_vec_upper_demo.ae` |
| `std/std/str_vec_lens.ae` | `str_vec_lengths`, `str_vec_max_len` | `examples/str_vec_lens_demo.ae` |
| `std/std/str_pad_table.ae` | `format_table_row` | `examples/str_pad_table_demo.ae` |
| `std/std/str_pad_box.ae` | `format_box_border`, `format_box_line` | `examples/str_pad_box_demo.ae` |
| `std/std/str_dedent.ae` | `dedent_prefix` | `examples/str_dedent_demo.ae` |
| `std/std/str_prefix_lines.ae` | `prefix_lines` | `examples/str_prefix_lines_demo.ae` |
| `std/std/str_suffix_lines.ae` | `suffix_lines` | `examples/str_suffix_lines_demo.ae` |
| `std/std/str_remove.ae` | `remove_all_str` | `examples/str_remove_demo.ae` |
| `std/std/str_surround.ae` | `surround`, `wrap_parens`, `wrap_brackets` | `examples/str_surround_demo.ae` |
| `std/std/str_ensure.ae` | `ensure_prefix`, `ensure_suffix` | `examples/str_ensure_demo.ae` |
| `std/std/math_median3.ae` | `median3_i64`, `in_range_i64` | `examples/math_median3_demo.ae` |
| `std/std/math_isqrt.ae` | `isqrt_i64` | `examples/math_isqrt_demo.ae` |
| `std/std/math_prime.ae` | `is_prime_i64` | `examples/math_prime_demo.ae` |
| `std/std/math_seq.ae` | `fib_i64`, `factorial_i64` | `examples/math_seq_demo.ae` |
| `std/std/str_camel.ae` | `to_camel_case`, `to_pascal_case`, `camel_to_snake` | `examples/str_camel_demo.ae` |
| `std/std/str_split_n.ae` | `split_n` | `examples/str_split_n_demo.ae` |
| `std/std/vec_rotate.ae` | `vec_rotate_left_i64`, `vec_rotate_right_i64` | `examples/vec_rotate_demo.ae` |
| `std/std/net_addr.ae` | `ipv4_parse`, `ipv4_format`, `ipv4_is_private`, `ipv4_is_loopback`, `ipv4_is_multicast` | `examples/net_addr_demo.ae` |
| `std/std/math_mod.ae` | `mod_floor_i64`, `div_floor_i64` | `examples/math_mod_demo.ae` |
| `std/std/time_parse.ae` | `parse_hms`, `parse_hms_or` | `examples/time_parse_demo.ae` |
| `std/std/vec_set_i64.ae` | `vec_union_i64`, `vec_intersect_i64`, `vec_difference_i64`, `vec_is_subset_i64`, `vec_set_equal_i64` | `examples/vec_set_i64_demo.ae` |
| `std/std/vec_median.ae` | `vec_median_i64` | `examples/vec_median_demo.ae` |
| `std/std/str_trim_chars.ae` | `trim_chars`, `trim_start_chars`, `trim_end_chars` | `examples/str_trim_chars_demo.ae` |
| `std/std/str_replace_pairs.ae` | `replace_pairs` | `examples/str_replace_pairs_demo.ae` |
| `std/std/url_join.ae` | `url_join` | `examples/url_join_demo.ae` |
| `std/std/str_shell_split.ae` | `shell_split` | `examples/str_shell_split_demo.ae` |
| `std/std/str_contains_any.ae` | `contains_any`, `contains_all`, `find_any` | `examples/str_contains_any_demo.ae` |
| `std/std/vec_join.ae` | `vec_join_i64`, `vec_join_f64` | `examples/vec_join_demo.ae` |
| `std/std/vec_window.ae` | `vec_window_sum_i64`, `vec_window_max_i64`, `vec_window_min_i64` | `examples/vec_window_demo.ae` |
| `std/std/math_round.ae` | `floor_to_multiple_i64`, `ceil_to_multiple_i64`, `round_to_multiple_i64` | `examples/math_round_demo.ae` |
| `std/std/str_truncate_words.ae` | `truncate_words` | `examples/str_truncate_words_demo.ae` |
| `std/std/vec_edit.ae` | `vec_remove_at_i64`, `vec_insert_at_i64` | `examples/vec_edit_demo.ae` |
| `std/std/vec_resize.ae` | `vec_resize_i64` | `examples/vec_resize_demo.ae` |
| `std/std/str_chars.ae` | `remove_chars`, `keep_chars`, `split_any`, `count_char` | `examples/str_chars_demo.ae` |
| `std/std/vec_take_while.ae` | `vec_take_while_i64`, `vec_drop_while_i64` | `examples/vec_take_while_demo.ae` |
| `std/std/math_log.ae` | `ilog2_i64`, `ilog10_i64` | `examples/math_log_demo.ae` |
| `std/std/csv_table.ae` | `csv_rows`, `csv_column`, `csv_header_index` | `examples/csv_table_demo.ae` |
| `std/std/vec_transform.ae` | `vec_map_i64`, `vec_filter_i64` | `examples/vec_transform_demo.ae` |
| `std/std/vec_fold.ae` | `vec_fold_i64` | `examples/vec_fold_demo.ae` |
| `std/std/vec_running.ae` | `vec_running_max_i64`, `vec_running_min_i64` | `examples/vec_running_demo.ae` |
| `std/std/str_trim_lines.ae` | `trim_lines`, `drop_blank_lines` | `examples/str_trim_lines_demo.ae` |
| `std/std/vec_top_k.ae` | `vec_top_k_i64` | `examples/vec_top_k_demo.ae` |
| `std/std/str_positions.ae` | `find_all_positions` | `examples/str_positions_demo.ae` |
| `std/std/vec_matrix.ae` | `matrix_row_sums`, `matrix_column_sums`, `matrix_transpose` | `examples/vec_matrix_demo.ae` |
| `std/std/math_bits.ae` | `popcount_i64`, `bit_length_i64` | `examples/math_bits_demo.ae` |
| `std/std/math_geometry.ae` | `manhattan_i64`, `chebyshev_i64`, `euclidean_f64` | `examples/math_geometry_demo.ae` |
| `std/std/str_vec_chunk.ae` | `str_vec_chunk` | `examples/str_vec_chunk_demo.ae` |
| `std/std/math_number.ae` | `is_perfect_square_i64`, `next_power_of_two_i64`, `triangular_i64` | `examples/math_number_demo.ae` |
| `std/std/json_read.ae` | `json_get_string`, `json_get_i64`, `json_get_bool`, `json_get_len`, `json_exists` | `examples/json_read_demo.ae` |
| `std/std/vec_stats_f64.ae` | `vec_sum_f64`, `vec_min_f64`, `vec_max_f64`, `vec_mean_f64`, `vec_variance_f64`, `vec_stddev_f64` | `examples/vec_stats_f64_demo.ae` |
| `std/std/vec_slice_f64.ae` | `vec_take_f64`, `vec_skip_f64` | `examples/vec_slice_f64_demo.ae` |
| `std/std/vec_map_f64.ae` | `vec_scale_f64`, `vec_offset_f64`, `vec_filter_gt_f64`, `vec_filter_lt_f64` | `examples/vec_map_f64_demo.ae` |
| `std/std/vec_sort_f64.ae` | `sort_f64_copy`, `is_sorted_f64` | `examples/vec_sort_f64_demo.ae` |
| `std/std/vec_unique_f64.ae` | `vec_unique_f64` | `examples/vec_unique_f64_demo.ae` |
| `std/std/vec_fold_f64.ae` | `vec_fold_f64` | `examples/vec_fold_f64_demo.ae` |
| `std/std/vec_zip_f64.ae` | `vec_add_f64`, `vec_dot_f64` | `examples/vec_zip_f64_demo.ae` |
| `std/std/str_bytes.ae` | `byte_length`, `char_length`, `truncate_utf8` | `examples/str_bytes_demo.ae` |
| `std/std/word_count.ae` | `word_counts`, `word_frequency` | `examples/word_count_demo.ae` |
| `std/std/http_route.ae` | `route_match`, `route_param` | `examples/http_route_demo.ae` |
| `std/std/http_cookie.ae` | `cookie_get`, `cookie_build` | `examples/http_cookie_demo.ae` |
| `std/std/http_auth.ae` | `basic_auth_header`, `basic_auth_parse` | `examples/http_auth_demo.ae` |
| `std/std/vec_sort_str.ae` | `sort_str_copy`, `is_sorted_str` | `examples/vec_sort_str_demo.ae` |
| `std/std/str_order.ae` | `str_cmp`, `str_less`, `str_greater` | `examples/str_order_demo.ae` |
| `std/std/term_ansi.ae` | `ansi_fg_rgb`, `ansi_bold`, `ansi_reset`, `strip_ansi` | `examples/term_ansi_demo.ae` |
| `std/std/filename_safe.ae` | `sanitize_filename` | `examples/filename_safe_demo.ae` |
| `std/std/vec_histogram.ae` | `vec_histogram_i64` | `examples/vec_histogram_demo.ae` |
| `std/std/vec_scan_f64.ae` | `vec_prefix_sum_f64`, `vec_deltas_f64` | `examples/vec_scan_f64_demo.ae` |
| `std/std/parse_list.ae` | `IntListResult`, `parse_i64_list`, `FloatListResult`, `parse_f64_list` | `examples/parse_list_demo.ae` |
| `std/std/math_finance.ae` | `simple_interest`, `compound_growth` | `examples/math_finance_demo.ae` |
| `std/std/vec_search_str.ae` | `binary_search_str`, `lower_bound_str`, `upper_bound_str` | `examples/vec_search_str_demo.ae` |
| `std/std/table.ae` | `format_grid_table` | `examples/table_grid_demo.ae` |
