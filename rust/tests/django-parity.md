# Django test parity

The [last Django test suite](https://github.com/MIT-Tab/black-rod/tree/58199652/tests) contains 915 test functions before parameterization across 82 files. Four additional files contain no test functions. The tables account for every archived case with links to the native assertions and describe the equivalent behavior for Django-specific checks, retired helpers, and migrations that precede the supported cutover.

## Cases reviewed in detail

Each row lists the archived test functions and the Rust assertions checked in the current revision. The archive names omit the common `test_` prefix.

### [test_bp_autoquals.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_bp_autoquals.py)

11 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| Six BP tournament types across 2025, 2026, and 2027, repeated saves and rebuilds, public contribution, and tournaments with only individual qualifications | `individual_bp_qualification_and_season_bonus` | [Season bonus and public standings][assertion-1] |
| Team placements in five BP events qualify without a current-season club bonus | `placement_bp_autoquals_use_same_bonus_rule` | [Placement qualification][assertion-2] |
| Both entry orders award one bonus. Lowering a regular placement removes the bonus and retains BP qualification | `bp_qual_then_points_qual_awards_bonus_once` | [Points qualification and rebuild][assertion-3] |
| A profile merge retains both individual sources and the single non-BP bonus | `later_non_bp_autoqual_earns_bonus_and_survives_merge` | [Profile merge and rebuild][assertion-4] |
| Result entry stores and removes a recipient, prefills the form, shows recipients on the public detail, and rejects invalid recipients and tournament types | `normal_data_entry_saves_and_removes_individual_recipients`, `invalid_individual_entry_is_rejected`, `entry_form_and_detail_show_individual_recipients` | [Result entry and detail][assertion-5] |
| Removing one individual source keeps the next source and the one bonus until the last source is removed | `removing_one_manual_source_keeps_other_source_of_same_type` | [Duplicate qualification sources][assertion-6] |
| Replay shows the zero-point individual marker and awards the bonus at the later regular event | `replay_defers_bonus_until_non_bp_qualification` | [Replay markers][assertion-7] |
| Live scoring highlights the added point contribution while the existing qualification remains unhighlighted | `live_bp_qualified_debater_can_later_earn_bonus` | [Public live club standings][assertion-8] |
| Django migration 0074 runs before the supported cutover at 0080. Native adoption preserves both seasons and a current-season rebuild corrects a stale bonus while preserving 2025. | `migration_recalculates_only_new_seasons` | [Selected-season rebuild][assertion-9], [Preserves the migrated data][assertion-10] |

### [test_urls_and_views.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_urls_and_views.py)

5 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| The native router compiles and registers the archived URL inventory | `urls_module_import`, `url_patterns_exist` | [Native router and inventory][assertion-11] |
| A client can request an unregistered route and receive a 404 | `client_can_make_requests` | [Unknown routes][assertion-12] |
| User login and view data reflect stored school, debater, and tournament relationships | `user_authentication_works`, `view_context_with_models` | [Login][assertion-13], [View relationships][assertion-14] |

### [test_school_views_visibility.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_school_views_visibility.py)

2 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| Synthetic schools are absent from the public directory and return 404 on detail | `school_list_view_excludes_synthetic_schools`, `school_detail_view_404s_for_synthetic_school` | [Directory visibility and 404s][assertion-15] |

### [test_rankings_utils.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_rankings_utils.py)

35 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| Historical school qualification display covers points and existing qualifications, including empty schools and qualification-only records | `get_qualled_debaters`, `get_qualled_debaters_no_quals`, `get_qualled_debaters_historical_season_is_read_only` | [Historical school response][assertion-16] |
| Historical backfill skips existing qualifiers, excluded schools and selected current or online seasons, and supports dry runs | `reconstruct_historical_point_quals_command_creates_missing_rows`, `reconstruct_historical_point_quals_skips_already_qualified_debaters`, `reconstruct_historical_point_quals_skips_excluded_schools`, `reconstruct_historical_point_quals_command_dry_run`, `reconstruct_historical_point_quals_command_all_excludes_current` | [Historical backfill and current awards][assertion-17], [All-season backfill][assertion-18] |
| Placement labels at each round boundary | `place_as_round` | [Placement labels][assertion-19] |
| Team award selection, non-scoring and absent results, hybrids and empty rosters, and reaffirmation | `update_toty_with_results`, `update_toty_ignores_results_excluded_from_points`, `update_toty_no_results`, `update_toty_hybrid_team`, `update_toty_with_reaff`, `update_toty_no_debaters`, `redo_rankings_toty`, `redo_rankings_handles_ties_and_zero_entries` | [Team, speaker, and novice awards][assertion-20], [Historical backfill and current awards][assertion-17] |
| School eligibility, qualifying speaker awards, non-scoring and absent results, and novice points | `update_soty_skips_debaters_without_school`, `update_soty_with_results`, `update_soty_ignores_results_excluded_from_points`, `update_soty_no_results`, `update_noty_with_results` | [Team, speaker, and novice awards][assertion-20] |
| Latest-only season seeding targets active profiles and derives their latest season from all participation | `seed_season_filters_can_limit_to_latest_for_active_season` | [Season seeding][assertion-21] |
| Offline club rebuilds preserve round-only teams, leave historical rows intact, remove stale points, and exclude Nationals and no-points results | `update_qual_points`, `update_qual_points_ignores_results_excluded_from_points`, `rebuild_coty_related_rankings_preserves_offline_coty_and_quals`, `rebuild_coty_related_rankings_preserves_round_only_teams`, `rebuild_coty_related_rankings_only_processes_relevant_teams`, `update_qual_points_does_not_autoqual_nationals` | [Selected-season club rebuild][assertion-22], [Historical backfill and current awards][assertion-17] |
| Online results award qualifications without club standings, skip non-scoring results, and retain the selected season | `update_qual_points_does_not_create_coty_for_online_season`, `update_qual_points_uses_historical_season_for_latest_season`, `update_online_quals`, `update_online_quals_ignores_results_excluded_from_points`, `update_online_quals_removes_existing_coty_for_online_season`, `recompute_coty_skips_online_season` | [Online qualification][assertion-23], [Merge removes the online club award][assertion-24] |

### [test_points_utils.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_points_utils.py)

5 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| Online points breakpoints | `online_points_piecewise_breakpoints` | [Online points][assertion-25] |
| Team size bands, ghost points and extreme places | `team_points_respects_size_bands`, `extreme_places_drop_to_zero` | [Team points][assertion-26], [Speaker points][assertion-27] |
| Speaker and novice decay and caps | `speaker_points_decay_by_two_point_five`, `novice_points_cap_and_decay` | [Speaker points][assertion-27], [Novice points][assertion-28] |

### [test_standings_replay.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_standings_replay.py)

8 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| Timeline and club qualification markers, scoring exclusions, date validation, cutoff, filters, and persisted standings | `replay_api_returns_all_markers_and_timeline`, `replay_and_snapshot_exclude_results_that_do_not_count_for_points`, `standings_snapshot_through_date_limits_markers`, `standings_snapshot_requires_valid_date`, `replay_api_board_limit_filters`, `coty_replay_is_read_only_for_persisted_rankings`, `team_detail_limit_parameter` | [Replay, snapshots, and limits][assertion-29] |
| Club of the Year is the active replay tab when requested | `replay_page_accepts_coty_default` | [Replay browser test][assertion-30] |

### [test_doty.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_doty.py)

16 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| Combined and separate marker selection, qualification-only partners, and the best six events | `example_combines_one_marker_and_includes_qual_only_partner`, `alternatives_award_two_markers_for_top_speaking_and_winning`, `best_six_are_selected_after_combining_components` | [Combined marker selection][assertion-31] |
| Nine- and twelve-marker caps, independent standings, and qualification events outside the best six | `alternatives_cap_the_shared_pool_at_nine_or_twelve`, `alternatives_include_tournaments_outside_original_best_six`, `each_version_ranks_independently_and_allows_one_marker_type` | [Preview authorization and transfers][assertion-32], [Separate marker selection][assertion-33] |
| Competition ranks and ties depend on the marker budget | `alternative_ties_are_computed_for_each_budget`, `competition_ranks_skip_places_after_a_tie` | [Ranking ties][assertion-34] |
| Event and award eligibility, ties, ghost points and season-specific reaffirmation | `component_flags_ties_ghost_points_and_excluded_results`, `school_eligibility_zero_markers_and_speaker_only_results`, `reaffirmation_moves_both_components_to_new_profile_for_that_season` | [Award eligibility][assertion-35], [Preview authorization and transfers][assertion-32] |
| Full season display, authorization, empty and invalid seasons, no writes and fixed query count | `admin_page_lists_full_season_and_never_writes`, `anonymous_regular_and_staff_users_cannot_compute_preview`, `dynamic_seasons_defaults_invalid_selection_and_empty_season`, `no_tournaments`, `query_count_does_not_grow_per_debater` | [Preview authorization and transfers][assertion-32], [Read-only preview and query count][assertion-36] |

### [test_immaculate_grid.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_immaculate_grid.py)

21 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| Fixed standard-time midnight and inclusive category and pairing cooldowns | `day_changes_at_midnight_standard_time_even_in_summer`, `cooldowns_include_last_21_and_100_days_and_ignore_axis_order` | [Daily reset][assertion-37], [Cooldown boundaries][assertion-38] |
| Stable board selection, intersection and recency bounds, viable scores, and point floors | `board_selection_is_stable_and_scores_use_the_shared_range`, `board_selection_does_not_publish_undersized_or_unscorable_cells`, `every_intersection_needs_ten_recent_debaters`, `rejects_overly_broad_clues_and_intersections`, `generation_rejects_intersections_without_two_viable_answers`, `board_lifts_low_scoring_square_to_minimums_without_lifting_easy_answers` | [Generation boundaries][assertion-39] |
| Partnership layout, minimum clue types, and smaller partner intersections | `board_allows_one_partnership_per_axis_and_repeated_placement_kind`, `board_still_requires_at_least_four_types`, `partner_squares_allow_five_answers_including_three_recent` | [Partnership layout][assertion-40], [Partner boundaries][assertion-41] |
| Attendance windows and rarity by era, career length, attendance, and achievements | `attendance_thresholds_keep_semesters_years_and_careers_separate`, `rarity_rises_with_older_results_fewer_points_and_less_prestige`, `age_is_a_small_factor_for_recent_careers_and_a_large_one_for_older_eras`, `longer_careers_receive_fewer_points_with_other_factors_equal`, `recent_champions_stay_less_rare_than_current_debaters_with_fewer_achievements`, `frequent_attendance_lowers_rarity_without_standings_points` | [Attendance windows][assertion-42], [Rarity factors][assertion-43] |
| Frequency discount, score curve and rarity color boundaries | `more_frequent_qualifying_results_receive_fewer_points`, `score_curve_spreads_middle_scores_without_granting_extra_hundreds`, `four_seasons_away_offsets_attendance_and_standings_for_a_familiar_career`, `rarity_band_boundaries_match_share_emojis` | [Score curve][assertion-44], [Rarity boundaries][assertion-45] |

### [test_immaculate_grid_views.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_immaculate_grid_views.py)

39 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| Giving up reveals a valid low-value answer, locks the cell, and charges zero points | `give_up_reveals_the_lowest_scoring_answer_and_freezes_the_square` | [Daily HTTP play][assertion-46], [Lowest answer][assertion-47] |
| Login, stale forms, per-account state, scoring, and duplicate guesses across cells and linked profiles | `grid_search_and_guesses_require_login`, `incorrect_guesses_cost_attempts_and_correct_guesses_lock_the_name_and_cell`, `daily_progress_is_per_account_and_old_board_forms_expire`, `saved_games_charge_for_each_miss_and_allow_correct_guesses_after_nine`, `profiles_linked_after_publication_cannot_solve_two_squares`, `same_answer_cannot_fill_two_squares_or_add_a_penalty` | [Daily HTTP play][assertion-46], [Completed board and review][assertion-48], [Saved play][assertion-49], [Stale daily form][assertion-50] |
| Share text, completed controls, and rarity colors including a square with a low maximum | `share_results_gives_square_scores_and_hides_guessed_names`, `finished_grid_remains_shareable`, `copied_results_include_each_answers_rarity_color`, `square_best_below_fifty_shares_rare_label_in_grid_and_answer_review` | [Daily HTTP play][assertion-46], [Completed board and review][assertion-48], [Exact copy text][assertion-51] |
| Full-name prefixes, linked-profile result caps, and hidden profiles as answers | `search_matches_ben_koch_when_extending_a_partial_name`, `hidden_debaters_remain_searchable_and_scorable`, `linked_search_profiles_share_one_person_and_do_not_use_up_result_slots` | [Grid search][assertion-52], [Daily HTTP play][assertion-46] |
| Saved board loading reuses published data and defers decoding | `saved_board_refresh_skips_generation_and_loading_answer_maps` | [Saved SQLite preview][assertion-53], [PostgreSQL preview][assertion-54] |
| Personal completion gates, published scores and clues, linked deduplication, and dated near misses | `answer_review_requires_the_current_account_to_finish`, `completed_answer_review_uses_frozen_scores_and_deduplicates_linked_profiles`, `completed_review_uses_both_published_clues_for_own_misses`, `answer_review_explains_shortfalls_using_profile_hidden_results` | [Daily HTTP play][assertion-46], [Published review fixtures][assertion-55] |
| Daily, weekly, all-time and career rankings, viewer access, and incognito display | `leaderboard_previews_top_three_and_sums_only_this_weeks_active_boards`, `viewing_other_players_board_requires_solving_todays_grid`, `incognito_preserves_scores_and_answers_without_exposing_the_player`, `past_player_boards_require_login_and_stay_within_current_week`, `all_time_leaderboard_caps_completed_daily_scores_and_excludes_replacements`, `career_rankings_use_daily_attempts_and_exclude_incognito_replacements_and_future` | [Daily and weekly ranks][assertion-56], [Daily HTTP play][assertion-46], [Past board access][assertion-57], [Career ranks][assertion-58] |
| Clue privacy, real replacement generation, retained guesses, stale writes, and merge inheritance | `hidden_partner_replaces_todays_board_and_keeps_old_progress_separate`, `hidden_clue_remains_private_when_no_replacement_is_possible`, `hidden_debater_flag_survives_profile_merge` | [Replacement generation][assertion-59], [Retired board writes][assertion-60], [Private clue without replacement][assertion-50], [Merge privacy and undo][assertion-24] |
| Career scoring, dated clues and eligibility, partner and attendance counts, and linked initials | `scoring_combines_linked_career_spans_and_season_points`, `catalog_uses_dated_results_and_linked_profiles_without_naming_hidden_people`, `host_clues_require_recent_results_and_accept_historical_answers`, `novice_and_varsity_clue_requires_winning_speaker_in_both_divisions`, `partner_frequency_counts_distinct_tournaments_across_profiles_and_divisions`, `attendance_counts_nonplacing_and_public_round_only_entries`, `name_clues_use_initials_from_the_same_linked_profile`, `multi_host_clue_counts_varsity_semifinals_at_distinct_hosts_in_one_season` | [Linked clue eligibility][assertion-61], [Rarity scoring][assertion-62], [Dated clues and privacy][assertion-63] |
| Practice start, solved and given-up cells, daily isolation, restart, public shares, and rankings | `infinite_grid_keeps_daily_progress_and_rankings_separate`, `infinite_leaderboard_only_contains_completed_games_and_ranks_penalties`, `infinite_grid_can_be_completed_entirely_by_giving_up` | [Solved practice board][assertion-64], [Practice restart][assertion-65], [Public results][assertion-66], [Practice ranks][assertion-67], [Give-up completion][assertion-68] |

### [test_api_views.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_api_views.py)

23 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| Active schools, activity order, limit, required fields and cached responses | `active_schools_only`, `schools_ordered_by_activity`, `limit_to_25_schools`, `APIActiveSchoolListViewTest.schools_have_required_fields`, `empty_when_no_active_schools`, `APIActiveSchoolListViewTest.response_is_cached` | [Active and cached school lists][assertion-69] |
| All schools by competition recency, with bounded queries and cached responses | `all_schools_returned`, `schools_ordered_by_recent_competition`, `schools_recent_competition_sort_is_not_n_plus_one`, `APIAllSchoolListViewTest.schools_have_required_fields`, `APIAllSchoolListViewTest.response_is_cached` | [Cached list][assertion-69], [Recency and eligibility][assertion-70], [Query count][assertion-71] |
| School rosters, five-season cutoff, status labels and ordering, and absence cases | `school_debaters_returns_active_debaters`, `school_debaters_includes_school_info`, `debater_fields_present`, `debaters_ordered_by_recent_competition`, `debaters_recent_competition_sort_is_not_n_plus_one`, `nonexistent_school_returns_404`, `school_with_no_debaters`, `status_display`, `debaters_from_different_school_excluded` | [Roster fixtures][assertion-70], [Query count][assertion-71], [Serialization fixture][assertion-72] |
| Schedule JSON and HTML, selected seasons and historical BIPOC qualification notes | `schedule_structure_matches_html`, `old_season_bipoc_no_autoqual_note`, `custom_season` | [Schedule fixtures][assertion-73] |

### [test_api_serializers.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_api_serializers.py)

5 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| School payload, both divisions, nullable school, and outreach opt-in and opt-out | `serialize_school`, `serialize_debater_with_school`, `serialize_debater_without_school`, `serialize_novice_debater`, `region_fields_included_only_when_visible` | [Serialization fixture][assertion-72] |

### [test_school_views.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_school_views.py)

16 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| Directory search, ordering and paging, legacy query behavior, and autocomplete | `school_list_view`, `school_search_view`, `school_filter_by_region`, `school_ordering`, `school_pagination`, `school_autocomplete_view`, `school_autocomplete_no_query` | [School directory][assertion-74] |
| Current season without a redirect, roster, qualification and hosted tournament history | `school_detail_redirect_without_season`, `school_detail_view`, `school_with_tournaments`, `school_with_multiple_debaters`, `school_with_multiple_tournaments`, `school_statistics_display` | [School profile][assertion-14] |
| Synthetic and missing schools | `synthetic_school_hidden_from_list`, `synthetic_school_detail_returns_404`, `nonexistent_school_404` | [Directory visibility and 404s][assertion-15] |

### [test_team_views.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_team_views.py)

13 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| Public team list and legacy search and school query arguments | `team_list_view`, `team_search_view`, `team_filter_by_school` | [Directory visibility and 404s][assertion-15] |
| Hybrid teams, participation, awards, nullable scores and filtered rosters | `team_detail_view`, `team_with_results`, `team_with_multiple_results`, `hybrid_team_display`, `team_statistics_view`, `team_detail_api_preserves_null_round_stats`, `team_detail_hides_synthetic_debaters` | [Team profile][assertion-75], [Directory visibility and 404s][assertion-15] |
| Synthetic and missing teams | `synthetic_team_hidden_from_list`, `synthetic_team_detail_returns_404`, `nonexistent_team_404` | [Directory visibility and 404s][assertion-15] |

### [test_debater_views.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_debater_views.py)

26 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| Directory filters and synthetic and missing debaters | `debater_list_view`, `debater_search_view`, `synthetic_debater_hidden_from_list`, `debater_filter_by_school`, `nonexistent_debater_404`, `synthetic_debater_detail_returns_404` | [Debater filters][assertion-76], [Directory visibility and 404s][assertion-15] |
| Public profiles with and without awards, including several awards from one event | `debater_detail_view`, `debater_with_results`, `debater_statistics_view`, `debater_with_no_results` | [Speaker award rows][assertion-77], [Serialization fixture][assertion-72] |
| Linked names and owner-only ELO settings | `also_debated_under_section`, `debater_profile_edit_can_update_elo_override` | [Profile ownership][assertion-78] |
| Optional partner chart and synthetic partnerships | `debater_detail_shows_partner_breakdown_pie_chart`, `debater_detail_hides_partner_breakdown_pie_chart_by_default`, `debater_detail_excludes_synthetic_partners_and_teams`, `partner_breakdown_excludes_synthetic_partner_on_non_synthetic_team` | [Partner chart][assertion-79] |
| Tab card control, disabled by default and available with the feature flag | `debater_detail_hides_view_tab_card_by_default`, `debater_detail_shows_view_tab_card_when_feature_enabled` | [Tab card and CSV controls][assertion-80] |
| Judge and tournament organizer contact opt-ins | `dino_judge_list_view`, `dino_to_list_view` | [Outreach directories][assertion-81] |
| CSV download links, access and headers for accounts with and without permission | `debater_detail_shows_csv_button_for_user_with_debug_permission`, `debater_detail_hides_csv_button_for_unlinked_user_without_permission`, `debater_tab_cards_csv_download_works_for_user_with_debug_permission` | [Tab card and CSV controls][assertion-80] |
| Linked and imported ballots, elimination role handling, forfeits, and byes in CSV | `debater_tab_cards_csv_includes_rows_from_linked_debaters`, `debater_tab_cards_csv_keeps_outround_roles_blank_even_with_imported_aliases`, `debater_tab_cards_csv_includes_wf_lf_and_bye_rounds_without_stats` | [Career CSV rows][assertion-82] |

### [test_speaks_distributions.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_speaks_distributions.py)

2 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| No samples produce a null mean and chart with an empty correspondence | `empty_round_distribution` | [Empty sample][assertion-83] |
| One score fixes the quartile and mean, with exactly one correspondence and chart point at 100% | `single_score_distribution_is_defined_and_reaches_100_percent` | [One score][assertion-84] |

### [test_team_utils.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_team_utils.py)

7 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| Team lookup creates and reuses the roster and derives exact names for same-school and unaffiliated partners | `TeamUtilityTests.get_or_create_team_creates_and_names_team`, `TeamUtilityTests.get_or_create_team_returns_existing_team`, `TeamUtilityTests.update_name_handles_unaffiliated_debaters` | [Team roster and name][assertion-85] |
| Restricted video access distinguishes superusers, the explicit video permission, the private-video flag, and guests | `VideoPermissionTests.superuser_can_view_any_video`, `VideoPermissionTests.authenticated_user_with_view_permission_is_allowed`, `VideoPermissionTests.accounts_only_requires_private_video_flag`, `VideoPermissionTests.unauthenticated_user_blocked_unless_public` | [Public and restricted video requests][assertion-86] |

### [test_pipeline_tournament_filters.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_pipeline_tournament_filters.py)

5 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| Novice tournament type and name honor the inclusion setting. Pro-Am type and names are always excluded before rating even when Pro-Am rounds may receive ratings. | `elo_excludes_novice_tournament_by_qual_type`, `elo_excludes_proam_tournament_by_qual_type`, `elo_still_honors_include_novice_for_qual_type_filters`, `elo_always_excludes_proam_qual_type_even_if_flag_is_true`, `elo_still_excludes_by_name_when_qual_type_is_points` | [Type and name filters][assertion-87], [Rated Pro-Am rounds][assertion-88] |

### [test_speaks_statistics.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_speaks_statistics.py)

40 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| All nine tournament metrics, both seed groups, record and chart markup, and the admin-tools link | `SpeaksStatisticsTests.all_metrics_and_both_seed_groups`, `SpeaksStatisticsTests.page_and_admin_tools_link` | [Tournament metrics and chart][assertion-89], [Admin tools link][assertion-90] |
| Guests and signed-in users with exclusive preview access receive the expected login or denial response. Denied requests execute only authorization queries. | `SpeaksStatisticsTests.anonymous_regular_staff_and_preaccess_users_cannot_access` | [Access checks][assertion-90], [Query isolation][assertion-91] |
| Deleting the last usable scores leaves the page empty with no chart | `SpeaksStatisticsTests.empty_page_and_missing_metrics` | [Empty report][assertion-90] |
| Scored seasons appear newest first and maintain independent distributions even when a newer unscored tournament exists | `SpeaksStatisticsTests.seasons_are_dynamic_and_newest_first`, `SpeaksStatisticsTests.round_distributions_are_separate_for_each_season` | [Season ordering and separate means][assertion-92] |
| Panel ballots average into a single sample before tournament totals. Correspondence includes fractional scores, ties, and unobserved whole scores. | `SpeaksStatisticsTests.panels_are_averaged_before_totalling`, `SpeaksStatisticsTests.panel_ballots_count_as_one_individual_speak_sample`, `SpeaksStatisticsTests.correspondence_includes_ties_and_unobserved_whole_scores` | [Panel averaging and correspondence][assertion-89] |
| Missing or zero scores affect the relevant cards. Individual observations still group by final record and retain known scores from incomplete cards and unknown records. | `SpeaksStatisticsTests.missing_scores_exclude_only_the_affected_candidates`, `SpeaksStatisticsTests.zero_speaks_are_not_complete_team_scores`, `SpeaksStatisticsTests.unknown_outcomes_exclude_only_the_affected_seed_candidates`, `SpeaksStatisticsTests.individual_speaks_group_by_final_record_with_counts_and_means`, `SpeaksStatisticsTests.individual_samples_from_incomplete_cards_are_retained`, `SpeaksStatisticsTests.unknown_records_remain_in_the_overall_distribution` | [Qualifying cards, record counts, and quartiles][assertion-93] |
| Duplicate preliminary round numbers exclude the affected cards and suppress duplicate speaker observations | `SpeaksStatisticsTests.duplicate_round_numbers_are_not_complete_cards`, `SpeaksStatisticsTests.duplicate_speaker_round_numbers_do_not_inflate_the_distribution` | [Duplicate cards and observations][assertion-94] |
| Varsity and novice elimination appearances identify distinct breakers and exclude explicit, legacy, and canonical elimination scores | `SpeaksStatisticsTests.eliminations_identify_breakers_without_polluting_prelim_totals`, `SpeaksStatisticsTests.novice_elimination_appearances_are_counted_once`, `SpeaksStatisticsTests.canonical_stage_excludes_elimination_speaks` | [Breaking partnerships and elimination scores][assertion-95] |
| Tied official speaker places include both scores. Seed ranking uses complete rank totals and retains unresolved ties. | `SpeaksStatisticsTests.speaker_ties_follow_displayed_places`, `SpeaksStatisticsTests.seed_rank_tiebreak_and_unresolved_ties` | [Official ties and seed rankings][assertion-96] |
| Reported field size permits scores from available cards, with each contributing tournament counted in all four seed metrics | `SpeaksStatisticsTests.reported_field_size_does_not_discard_available_seed_samples`, `SpeaksStatisticsTests.multiple_partially_scored_tournaments_each_contribute_seed_samples` | [Available fields and tournament counts][assertion-97] |
| Round and result records match by partnership, duplicate award partnerships count once, and imported side aliases resolve placeholder teams | `SpeaksStatisticsTests.results_match_rounds_by_partnership_instead_of_team_record_id`, `SpeaksStatisticsTests.duplicate_result_partnerships_are_not_counted_twice`, `SpeaksStatisticsTests.rounds_for_duplicate_team_records_form_one_complete_card`, `SpeaksStatisticsTests.imported_side_aliases_resolve_placeholder_round_teams` | [Partnership and alias resolution][assertion-98] |
| Linked speaker profiles share a total, and canonical import metadata establishes winning sides and rosters through conflicting legacy fields | `SpeaksStatisticsTests.linked_speaker_profiles_share_one_tournament_total`, `SpeaksStatisticsTests.canonical_metadata_provides_partnerships_and_winners`, `SpeaksStatisticsTests.canonical_winner_takes_precedence_over_the_legacy_victor_field` | [Canonical winners and speaker totals][assertion-99] |
| Novice partnerships can earn varsity breaking recognition. The earliest linked profile determines novice eligibility. | `SpeaksStatisticsTests.novice_partnerships_breaking_in_varsity_are_included`, `SpeaksStatisticsTests.linked_profiles_do_not_restart_novice_eligibility` | [First-season eligibility][assertion-100] |
| Absent awards can be reconstructed from complete totals, including the tenth speaker. An official winner with missing scores appears blank. | `SpeaksStatisticsTests.missing_awards_are_reconstructed_from_summed_speaker_scores`, `SpeaksStatisticsTests.tenth_speaker_can_be_reconstructed_without_awards`, `SpeaksStatisticsTests.missing_official_winner_scores_do_not_substitute_another_speaker` | [Award reconstruction and blank scores][assertion-101] |
| Round distributions show every scheduled record, distinguish tournament lengths, and retain observations in seasons with only incomplete cards | `SpeaksStatisticsTests.seasons_with_only_partial_cards_still_show_individual_distribution`, `SpeaksStatisticsTests.different_tournament_lengths_have_separate_record_columns`, `SpeaksStatisticsTests.five_round_table_includes_all_six_records` | [Scheduled-round columns][assertion-102], [Partial cards][assertion-103] |
| Empty tournament samples have null quartiles, and two distinct scores define an interpolated first quartile | `SpeaksStatisticsTests.empty_and_interpolated_samples` | [Empty and interpolated quartiles][assertion-104] |

### [test_school_admin_security.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_school_admin_security.py)

32 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| Dashboard, edit, and creation access distinguish guests, ordinary accounts, members, and superusers with assigned schools | `SchoolAdminSecurityTest.unauthenticated_cannot_access_dashboard`, `SchoolAdminSecurityTest.regular_user_cannot_access_dashboard`, `SchoolAdminSecurityTest.regular_user_cannot_edit_any_debater`, `SchoolAdminSecurityTest.regular_user_cannot_create_debater`, `SchoolAdminSecurityTest.school_admin_can_edit_own_school_debater`, `SchoolAdminSecurityTest.school_admin_can_create_for_own_school`, `SchoolAdminSecurityTest.superuser_without_school_admin_cannot_access_dashboard`, `SchoolAdminSecurityTest.superuser_without_school_admin_cannot_edit_debater`, `SchoolAdminSecurityTest.superuser_with_school_admin_can_edit_debater` | [Roster route and record assertions][assertion-105] |
| Read and write authorization use the target school. Denied requests leave both schools’ records intact, and authorized edits preserve school affiliation. | `SchoolAdminSecurityTest.school_admin_cannot_edit_other_school_debater`, `SchoolAdminSecurityTest.school_admin_cannot_create_for_other_school`, `SchoolAdminSecurityTest.cannot_post_edit_without_permission`, `SchoolAdminSecurityTest.cannot_post_create_without_permission`, `SchoolAdminSecurityTest.school_admin_cannot_post_edit_other_school`, `SchoolAdminSecurityTest.school_admin_cannot_change_school_in_edit`, `SchoolAdminSecurityTest.cannot_bypass_school_check_with_direct_url`, `SchoolAdminPermissionEdgeCasesTest.school_admin_for_different_school_has_no_access` | [Roster route and record assertions][assertion-105] |
| The six-year roster cutoff applies to dashboard links and the edit page. Role removal takes effect on an existing session, and an inactive account cannot sign in. | `SchoolAdminSecurityTest.old_debater_not_visible_in_dashboard`, `SchoolAdminSecurityTest.old_debater_cannot_be_edited`, `SchoolAdminPermissionEdgeCasesTest.deleted_school_admin_loses_access`, `SchoolAdminPermissionEdgeCasesTest.inactive_user_cannot_access` | [Roster route and record assertions][assertion-105] |
| The creation limit counts five successful submissions per user | `SchoolAdminSecurityTest.daily_limit_enforced_per_user` | [Per-user daily quota][assertion-106] |
| First administrator becomes primary. Other administrators may add a member or remove themselves and cannot promote themselves or remove another member. | `SchoolAdminManagementPermissionsTest.non_primary_can_add_admin`, `SchoolAdminManagementPermissionsTest.non_primary_can_remove_self`, `SchoolAdminManagementPermissionsTest.non_primary_cannot_remove_other_admin`, `SchoolAdminManagementPermissionsTest.non_primary_cannot_set_primary`, `SchoolAdminManagementPermissionsTest.first_admin_added_becomes_primary` | [Role and primary transfer assertions][assertion-107] |
| Primary administrators can remove other members. A primary can remove their own membership after transferring it, and a superuser must install a new primary before removing the former one. | `SchoolAdminManagementPermissionsTest.primary_cannot_remove_self`, `SchoolAdminManagementPermissionsTest.primary_can_remove_other_admin`, `SchoolAdminManagementPermissionsTest.primary_can_transfer_then_remove_self`, `SchoolAdminManagementPermissionsTest.superuser_must_assign_new_primary_before_removing`, `SchoolAdminManagementPermissionsTest.superuser_can_transfer_primary_and_remove_old` | [Role and primary transfer assertions][assertion-107] |

### [test_school_admin.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_school_admin.py)

25 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| Persistence records account, school, timestamp, and primary state. Memberships permit multiple accounts and schools and enforce unique account-school pairs and one primary per school. | `SchoolAdminModelTest.school_admin_creation`, `SchoolAdminModelTest.school_admin_unique_together`, `SchoolAdminModelTest.school_admin_multiple_schools`, `SchoolAdminModelTest.school_multiple_admins`, `SchoolAdminModelTest.only_one_primary_per_school` | [Database constraints and record labels][assertion-108], [Role and primary transfer assertions][assertion-107] |
| The native site admin represents each membership with its username and school | `SchoolAdminModelTest.school_admin_string_representation` | [Database constraints and record labels][assertion-108] |
| Dashboard and navigation honor authentication and membership. A roster includes debaters at the six-year cutoff and omits older and other-school records. | `SchoolAdminDashboardViewTest.dashboard_requires_authentication`, `SchoolAdminDashboardViewTest.dashboard_accessible_by_school_admin`, `SchoolAdminDashboardViewTest.dashboard_shows_recent_debaters_only`, `SchoolAdminDashboardViewTest.dashboard_accessible_by_superuser`, `SchoolAdminDashboardViewTest.dashboard_not_accessible_by_regular_user`, `school_admin_menu_validator`, `season_validation` | [Roster route and record assertions][assertion-105] |
| Members can change names and status. Season validation and school ownership protect existing records, and a superuser with both memberships can edit both rosters. | `SchoolAdminDebaterUpdateTest.update_debater_name`, `SchoolAdminDebaterUpdateTest.update_debater_status`, `SchoolAdminDebaterUpdateTest.cannot_set_latest_season_too_old`, `SchoolAdminDebaterUpdateTest.cannot_update_other_school_debater`, `SchoolAdminDebaterUpdateTest.cannot_update_old_debater`, `SchoolAdminPermissionsTest.admin_can_only_edit_own_school_debaters`, `SchoolAdminPermissionsTest.superuser_can_edit_all_debaters` | [Roster route and record assertions][assertion-105] |
| Authorized creation assigns the route’s school, rejects duplicates, and refuses actions on another school | `SchoolAdminDebaterCreateTest.create_debater`, `SchoolAdminDebaterCreateTest.created_debater_assigned_to_correct_school`, `SchoolAdminDebaterCreateTest.cannot_create_debater_for_other_school`, `SchoolAdminDebaterCreateTest.cannot_create_duplicate_debater` | [Roster route and record assertions][assertion-105] |
| The daily quota denies a sixth valid creation request and leaves the roster unchanged | `SchoolAdminDebaterCreateTest.daily_limit_enforced` | [Per-user daily quota][assertion-106] |

### [test_live_results.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_live_results.py)

27 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| A provisional result adds a repeatable cached award with the expected score, uses canonical routing and labels, and reads from a read-only database | `live_standings_are_ephemeral_and_cached_for_the_page`, `live_page_labels_provisional_results`, `build_only_reads_the_database` | [Read-only provisional page and cache][assertion-109] |
| Unsanctioned tournaments and hybrid teams leave the affected awards unmarked | `unsanctioned_tournament_does_not_affect_standings`, `hybrid_teams_do_not_earn_live_toty` | [Sanctioning and hybrid teams][assertion-110], [No banner for unsanctioned results][assertion-111] |
| Live award markers display the host label, tournament name, or default label before linking to the source. The native feed ignores results without a host ID. | `live_markers_use_host_school_name_with_fallbacks`, `tournament_without_host_is_ignored` | [Marker names and hostless results][assertion-112] |
| Official team or speaker entries suppress provisional results based on host, type, and date bounds. Schedule entries without results preserve provisional awards. | `already_imported_tournament_is_not_counted_twice`, `scheduled_tournament_without_results_does_not_hide_live_results`, `import_matching_preserves_type_and_date_bounds_for_nearby_events`, `import_dated_days_apart_still_deduplicates` | [Official results and date/type bounds][assertion-113] |
| Provisional and reviewed awards sort together by points. Club contribution controls address the same school rows with one tab and one expand-all control. | `live_markers_sort_with_reviewed_markers_by_points`, `live_page_shows_coty_debater_breakdown` | [Mixed markers and club controls][assertion-114] |
| Historical BP awards add six per qualifier with zero placement points. Existing points qualifications keep a single bonus and display the capped contribution. | `historical_bp_autoquals_award_coty_without_placement_points`, `existing_qualification_is_not_counted_twice` | [Historical BP awards][assertion-115], [Capped points and one bonus][assertion-116] |
| Without a live result, the club page displays the stored qualification and contribution breakout with no provisional highlights | `live_coty_matches_reviewed_breakdown_without_live_results` | [Reviewed contributions][assertion-117] |
| Live team names use canonical affiliations and last initials. Explicit IDs preserve unaffiliated status even for temporary or synthetic records. | `new_live_toty_rows_use_school_and_debater_initials`, `explicit_debater_ids_preserve_unaffiliated_status`, `new_live_team_uses_canonical_affiliation_and_last_names` | [Canonical names and affiliations][assertion-118], [Rendered names][assertion-109] |
| Live standings keep a bounded query count as schools and rosters grow | `standings_query_count_does_not_grow_with_rows` | [Query budget][assertion-71] |
| When a refresh is already running, a stale snapshot remains available without waiting | `concurrent_refresh_serves_stale_standings` | [Concurrent refresh][assertion-119] |
| The home page responds while an initial feed is pending. The banner appears after a sanctioned refresh and stays hidden for unsanctioned events. | `index_hides_banner_without_live_results`, `index_banner_appears_after_background_refresh`, `index_hides_banner_when_no_tournament_is_live` | [Home response and refreshed banner][assertion-111] |
| Committing reviewed rankings invalidates the live snapshot generation. A stale in-flight request can finish without replacing the refreshed snapshot. | `reviewed_rankings_update_clears_live_standings_after_commit`, `in_flight_refresh_cannot_publish_to_a_new_live_generation` | [Commit and refresh race][assertion-120] |
| Known and feed-supplied profiles honor school eligibility for provisional team, club, and varsity speaker awards. The archived test enabled provisional NOTY with a mock flag. Every production tournament type had that flag disabled, and the Rust feed keeps it disabled. | `all_live_standings_respect_school_oty_eligibility` | [School eligibility and novice feed behavior][assertion-121], [Team, speaker, and novice awards][assertion-20] |

### [test_models.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_models.py)

26 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| School names are unique, public URLs identify the stored school, and the form starts with standings eligibility selected | `SchoolModelTest.school_creation`, `SchoolModelTest.school_unique_name_constraint`, `SchoolModelTest.school_get_absolute_url`, `SchoolModelTest.school_included_in_oty_default`, `SchoolModelTest.school_included_in_oty_can_be_false` | [School constraints and removal][assertion-122], [Serialization fixture][assertion-72] |
| A school lookup belongs to its school and its server name is unique across schools | `SchoolLookupModelTest.school_lookup_creation`, `SchoolLookupModelTest.school_lookup_unique_server_name` | [School constraints and removal][assertion-122] |
| Debater creation defaults to varsity. Stored and rendered names trim whitespace and remove tags, and status choices serialize with their labels. | `DebaterModelTest.debater_creation`, `DebaterModelTest.debater_name_property`, `DebaterModelTest.debater_name_property_strips_whitespace`, `DebaterModelTest.debater_str_method`, `DebaterModelTest.debater_status_choices`, `DebaterModelTest.debater_save_strips_html_from_names` | [Debater form, status and outreach][assertion-123], [Serialization fixture][assertion-72] |
| Profile saves clear the stored regions without an outreach opt-in, and the outreach directory filters by region | `DebaterModelTest.region_is_cleared_when_outreach_disabled`, `DebaterModelTest.region_not_saved_without_opt_in`, `DebaterOutreachFilterTest.filter_by_region` | [Debater form, status and outreach][assertion-123] |
| The profile allows a missing school and provides the canonical URL | `DebaterOutreachFilterTest.debater_without_school`, `DebaterOutreachFilterTest.debater_get_absolute_url` | [Serialization fixture][assertion-72] |
| Tournament creation preserves the host, derives the first and repeated event names, and defaults to five rounds with support for custom round counts | `TournamentModelTest.tournament_creation`, `TournamentModelTest.tournament_custom_rounds`, `TournamentModelTest.tournament_name_suffix_logic` | [Tournament defaults and cutoffs][assertion-124], [Custom tournament rounds][assertion-125] |
| Manual names override generated names. The archived case named without_host supplied a host. The native correction test also covers an absent host. | `TournamentModelTest.tournament_without_host`, `TournamentModelTest.tournament_manual_name_override` | [Tournament defaults and cutoffs][assertion-124], [Custom tournament rounds][assertion-125] |
| Gender Minority and BIPOC events score qualification points, and finals autoqualification starts in 2025 | `TournamentModelTest.gm_and_bipoc_defaults`, `TournamentModelTest.gm_bipoc_autoqual_cutoff` | [Tournament defaults and cutoffs][assertion-124] |
| The archived placeholder asserts a literal True. The native migration smoke test verifies that the test runner can initialize the schema. | `example_model` | [Schema initialization][assertion-126] |

### [test_additional_models.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_additional_models.py)

20 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| The archived discovery placeholder asserts a literal True. Native CI runs the migration smoke test. | `simple_import` | [Schema initialization][assertion-126] |
| Persisted choices retain Points, Nationals, Novice, and public first-round video codes | `model_constants`, `tournament_qual_types`, `TestModelEdgeCases.tournament_different_qual_types` | [Tournament defaults and cutoffs][assertion-124], [Serialization fixture][assertion-72], [Video storage and access][assertion-86] |
| The team directory renders one and two members, keeps team display names, and escapes markup from external writers | `team_creation`, `team_display_escapes_names_stored_by_other_writers`, `team_string_representation`, `team_with_single_debater` | [Team names and rosters][assertion-127] |
| A saved round links both team rosters to its tournament and displays its label on the audit page | `TestRoundModel.round_creation`, `TestRoundModel.round_string_representation` | [Round storage and label][assertion-128] |
| A video stores its tournament, roles, round and visibility, and renders a label with the event and round | `TestVideoModel.video_creation`, `TestVideoModel.video_string_representation` | [Video storage and access][assertion-86] |
| Site settings persist and update one row per key. The native admin reports absence through an empty lookup and renders stored values as key and value. The archived fallback argument belonged to an unused Django accessor. | `TestSiteSettingModel.site_setting_creation`, `TestSiteSettingModel.site_setting_get_setting_method`, `TestSiteSettingModel.site_setting_set_setting_method`, `TestSiteSettingModel.site_setting_string_representation` | [Site setting lifecycle][assertion-129] |
| Blank names use the model fallback. The profile creation form stores a normalized name and its school. | `TestModelEdgeCases.debater_name_with_empty_strings`, `TestModelEdgeCases.debater_save_method`, `model_field_validation` | [Blank name fallback][assertion-130], [Debater form, status and outreach][assertion-123], [School constraints and removal][assertion-122] |
| The event keeps its stored season and renders the season range | `TestModelEdgeCases.tournament_season_display` | [Tournament defaults and cutoffs][assertion-124] |

### [test_model_coverage.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_model_coverage.py)

17 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| Tournament names reflect qualification type, host sequence and manual overrides, and the detail renders the season | `AdditionalModelTest.tournament_save_method_edge_cases`, `AdditionalModelTest.tournament_get_season_display`, `AdditionalModelTest.tournament_name_generation_with_multiple_tournaments`, `AdditionalModelTest.tournament_manual_name_override` | [Tournament defaults and cutoffs][assertion-124] |
| Debater data retains status choices and school relations. Last-name-only records have a readable public name. | `AdditionalModelTest.debater_status_choices`, `AdditionalModelTest.debater_name_with_edge_cases`, `AdditionalModelTest.debater_school_relationship` | [Debater form, status and outreach][assertion-123], [Serialization fixture][assertion-72] |
| Teams report one and two members, including partnerships across different schools | `AdditionalModelTest.team_methods_and_properties`, `AdditionalModelTest.team_with_single_debater`, `AdditionalModelTest.team_hybrid_detection` | [Team names and rosters][assertion-127], [Hybrid team profile][assertion-75] |
| Video URLs, event and round labels, stored permissions, and authenticated access | `AdditionalModelTest.video_model_properties`, `AdditionalModelTest.video_permissions_and_access` | [Video storage and access][assertion-86] |
| The editor stores both team and speaker placings and rejects a duplicate submission without losing existing results. The archive caught all exceptions in its database uniqueness assertion. The native editor applies that placement rule when results are submitted. | `AdditionalModelTest.result_models`, `AdditionalModelTest.model_unique_constraints` | [Persisted placements and duplicate rejection][assertion-131] |
| The admin can create and read a stored setting | `AdditionalModelTest.site_settings_model` | [Site setting lifecycle][assertion-129] |
| School, tournament, debater, and team names are rendered. The directory orders schools and includes each matching record. | `AdditionalModelTest.model_str_representations`, `AdditionalModelTest.model_ordering` | [School constraints and removal][assertion-122], [Tournament defaults and cutoffs][assertion-124], [Debater form, status and outreach][assertion-123], [Team names and rosters][assertion-127], [School ordering][assertion-74] |

### [test_database.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_database.py)

9 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| School and lookup identifiers are unique. A school deletion clears its debater and tournament links and deletes the lookup. | `DatabaseTestCase.school_unique_constraint`, `DatabaseTestCase.school_lookup_unique_constraint`, `DatabaseTestCase.foreign_key_relationships`, `DatabaseTestCase.cascade_behaviors` | [School constraints and removal][assertion-122] |
| Native save paths normalize debater data and preserve default school eligibility, varsity status, and five tournament rounds | `DatabaseTestCase.model_save_methods`, `DatabaseTestCase.model_defaults` | [School constraints and removal][assertion-122], [Debater form, status and outreach][assertion-123], [Tournament defaults and cutoffs][assertion-124] |
| Stored school eligibility, roster school membership, and varsity or novice status can each select the proper records | `QueryTestCase.school_filtering`, `QueryTestCase.debater_filtering`, `QueryTestCase.related_queries` | [School constraints and removal][assertion-122], [Debater form, status and outreach][assertion-123] |

### [test_admin_tools.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_admin_tools.py)

22 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| Admin Tools exposes resolver controls and links to scheduling, short-name audits, ELO invalidation, amendment upload, suggestions, and cleanup | `AdminToolsViewTest.admin_tools_shows_synthetic_resolution_form` | [Admin Tools controls][assertion-132] |
| Recomputing a selected season persists its club standings and offline or online qualifications | `AdminToolsViewTest.rankings_recompute_supports_coty_and_quals` | [Selected-season club rebuild][assertion-22], [Online qualification][assertion-23] |
| Cleanup lists unused and isolated synthetic records and preserves externally linked, partial, or newly referenced records with deletion and skip notices | `AdminToolsViewTest.synthetic_cleanup_lists_direct_and_isolated_synthetic_entities`, `AdminToolsViewTest.synthetic_cleanup_deletes_selected_entities_and_rechecks_references` | [Cleanup candidates and deletion][assertion-133] |
| A valid multipart amendment upload creates a round and ballot stats and shows its confirmation | `AdminToolsViewTest.round_amendment_upload_creates_round` | [Amendment upload and rollback][assertion-134] |
| Canonical duplicate suggestions exclude synthetic profiles | `AdminToolsViewTest.merge_suggestions_builder_excludes_synthetic_debaters` | [Canonical-only duplicate suggestions][assertion-135] |
| The page waits for Run and its selection limits debater and school matches, including abbreviated school names and acronyms | `AdminToolsViewTest.synthetic_resolution_suggestions_page_waits_for_run`, `AdminToolsViewTest.synthetic_resolution_suggestions_page_lists_scoped_debater_pair`, `AdminToolsViewTest.synthetic_resolution_suggestions_page_lists_scoped_school_pair`, `AdminToolsViewTest.synthetic_resolution_suggestions_page_matches_school_acronyms` | [Scoped suggestions and history][assertion-136] |
| A scoped school search finds a canonical name outside the real 10,000-record recent slice | `AdminToolsViewTest.synthetic_resolution_suggestions_school_scope_uses_name_blocking_beyond_recent_slice` | [Older canonical name][assertion-137] |
| Rejection is filtered on refresh. Accepting a debater or school match moves references and records the decision. | `AdminToolsViewTest.synthetic_resolution_suggestions_post_rejects_and_filters_pair`, `AdminToolsViewTest.synthetic_resolution_suggestions_post_resolves_debater`, `AdminToolsViewTest.synthetic_resolution_suggestions_post_resolves_school` | [Scoped suggestions and history][assertion-136] |
| Both direct and suggested resolutions record replayable development amendments with the source, target, type, and reason | `AdminToolsViewTest.synthetic_resolution_suggestions_post_records_round_amendment`, `AdminToolsViewTest.synthetic_resolution_records_round_amendment_in_development` | [Recorded resolution actions][assertion-138] |
| The development backfill recovers missing resolutions from matching audit logs and skips duplicate actions even when invoked concurrently | `AdminToolsViewTest.backfill_synthetic_resolution_actions_from_logs_adds_missing_actions` | [Backfill and duplicate recovery][assertion-139] |
| ELO shows cached state until invalidation, then recalculates changed results and displays the confirmation | `AdminToolsViewTest.elo_cache_invalidation_clears_cached_dashboard_state` | [ELO cache and confirmation][assertion-140] |
| Direct resolution keeps an unaffiliated teammate, moves the synthetic roster link to the canonical debater, and reports the outcome | `AdminToolsViewTest.synthetic_debater_resolution_restores_resolver_flow` | [Direct resolution and audit log][assertion-141] |
| The resolver searches debaters, schools, and teams by text and by ID with explicit synthetic and canonical filtering | `AdminToolsViewTest.resolver_debater_autocomplete_supports_id_and_synthetic_filter`, `AdminToolsViewTest.resolver_school_autocomplete_supports_id_and_synthetic_filter`, `AdminToolsViewTest.resolver_team_autocomplete_supports_id_and_synthetic_filter` | [All three autocomplete endpoints][assertion-142] |

### [test_admin_tournament_pipeline_audit.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_admin_tournament_pipeline_audit.py)

12 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| Superusers see calculated prelim and elimination completeness for eligible tournaments, can select incomplete rows, and see provenance plus round and import actions in the detail | `TournamentPipelineAuditViewTest.superuser_can_view_completeness_rows`, `TournamentPipelineAuditViewTest.non_superuser_cannot_access`, `TournamentPipelineAuditViewTest.tournament_audit_detail_lists_rounds_and_modify_links`, `TournamentPipelineAuditViewTest.tournament_audit_detail_lists_linked_import_actions` | [Audit overview and detail][assertion-143] |
| Creating a prelim with blank labels derives P2. Editing a ballot preserves names, updates the actual rosters and four imported aliases, and clears elimination scores. | `TournamentPipelineAuditViewTest.round_edit_updates_ballot_data`, `TournamentPipelineAuditViewTest.round_create_defaults_blank_canonical_name_from_stage_data` | [Round storage and label][assertion-128] |
| An elimination stage derives its canonical label and clears supplied speech roles and scores | `TournamentPipelineAuditViewTest.round_create_defaults_blank_canonical_name_from_outround_stage` | [Outround creation][assertion-144] |
| Development records create and delete actions with a stable import key and exports empty elimination scores | `TournamentPipelineAuditViewTest.round_create_records_amendment_json_in_development`, `TournamentPipelineAuditViewTest.outround_create_records_blank_stats_in_development`, `TournamentPipelineAuditViewTest.round_delete_view_deletes_round_and_records_amendment_in_development` | [Development round recording][assertion-145], [Import move and delete][assertion-146] |
| Moving an import updates its tournament and linked round. Deletion removes its links, imported rounds, and stats. | `TournamentPipelineAuditViewTest.tournament_import_move_view_moves_import_and_rounds`, `TournamentPipelineAuditViewTest.tournament_import_delete_view_deletes_import_and_linked_rounds` | [Import move and delete][assertion-146] |

### [test_admin.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_admin.py)

12 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| School, debater, and tournament records have meaningful admin labels and expected editable fields. Search and filter results match name, eligibility, status, and school. | `AdminTestCase.model_string_representations_for_admin`, `AdminTestCase.admin_list_display_fields_exist`, `AdminTestCase.admin_search_fields_work`, `AdminTestCase.admin_filter_fields_work`, `model_verbose_names` | [Admin model lists and forms][assertion-147], [Tournament defaults and cutoffs][assertion-124] |
| All seven imported models have working admin listings, and admins can find temporary synthetic debaters that the public directory hides | `AdminTestCase.new_models_are_registered_in_admin`, `AdminTestCase.debater_admin_includes_synthetic_temporary_rows` | [Admin model lists and forms][assertion-147] |
| Visibility changes apply to linked people. Attaching a new profile keeps an existing hidden group, and the raw ID widget provides a searchable lookup. | `AdminTestCase.debater_admin_checkbox_sets_and_clears_hidden_status_for_linked_names`, `AdminTestCase.linking_a_profile_does_not_accidentally_unhide_the_group`, `AdminTestCase.hidden_debater_admin_uses_searchable_lookup_instead_of_full_dropdown` | [Grid visibility and lookup widget][assertion-148] |
| The admin shows the tournament, both teams, round label and number, stat count, and imported result details | `AdminTestCase.round_admin_queryset_includes_stats_count_and_import_summary`, `AdminTestCase.round_admin_changelist_shows_round_context` | [Round list and import detail][assertion-149] |

### [test_agent_corrections.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_agent_corrections.py)

20 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| The API requires an active bearer credential with a stored hash, validates expiration and revocation, and enforces the owner and write permissions. Staff permissions and journal read-only access are tested through the web admin. | `auth_is_bearer_only_and_tokens_hashed`, `read_only_and_admin_permissions`, `admin_can_issue_token_once_and_revoke_through_browser` | [Browser permissions and credential lifecycle][assertion-150], [Protected journal and atomic round updates][assertion-151] |
| Read-only console credentials require an active superuser and a valid duration. The emitted token works until revoked. | `expiry_validation_and_console_admin_requirement` | [Credential command and revocation][assertion-152], [Browser permissions and credential lifecycle][assertion-150] |
| Scoped reads include synthetic records and imported metadata, paginate by cursor, and exclude private filters and fields | `reads_include_synthetic_members_provenance_and_pagination` | [Records, provenance, pagination, and privacy][assertion-153] |
| A round-stage correction clears stored stats and records provenance atomically. Preview, repeat, conflicting request IDs, invalid values, stale revisions, and undo all preserve the expected state. | `atomic_bulk_idempotency_and_reversible_stage_side_effects`, `failure_and_stale_revisions_roll_back_whole_batch` | [Protected journal and atomic round updates][assertion-151], [ELO source fingerprint][assertion-154] |
| Bulk references connect a new alias or empty import batch to another new record. Roster changes, provenance links, and deleted rounds, ballots, and judges can be restored. | `create_refs_membership_and_round_delete_restore_every_row`, `replacing_synthetic_team_members_is_complete_and_reversible`, `empty_create_and_bulk_references_for_missing_provenance` | [Referenced alias, roster, and round rollback][assertion-155], [Synthetic roster replacement][assertion-156], [Empty batch and dependent import][assertion-157] |
| Debater, school, and team merges reverse and reapply changes to their graph. The journal excludes unrelated qualification points. | `synthetic_merge_undo_restores_complete_database_graph`, `merge_journal_keeps_whole_table_scope_after_narrow_watch` | [Synthetic identity merges, undo, and redo][assertion-158] |
| Undo preserves a later round edit and keeps a created team still referenced by a result | `undo_refuses_later_edits_and_dependent_references` | [Conflicts and retained records][assertion-159] |
| ELO fingerprints and public search respond to committed edits and undo. Preview leaves both unchanged. | `fingerprint_changes_on_in_place_correction_and_undo`, `search_is_unchanged_by_preview_and_updated_after_undo` | [ELO source fingerprint][assertion-154], [Search before, after, and after undo][assertion-160] |
| A canonical merge reindexes colliding ballot scores, deduplicates shared aliases, and rewrites their metadata and judge references. Undo restores each record. | `canonical_merge_and_conflicting_scores_aliases_are_reversible` | [Alias and ballot collisions][assertion-161] |
| The agent validates payload shapes and supported filters, and the public proxy requires bearer access for private reads | `malformed_payloads_and_public_proxy_do_not_bypass_controls` | [Input validation and proxy authorization][assertion-162], [Browser permissions and credential lifecycle][assertion-150] |
| PostgreSQL tests serialize the correction against a concurrent writer and confirm that revocation is rechecked inside the write transaction | `revocation_is_rechecked_inside_write_transaction`, `postgres_serializes_ordinary_writers_with_agent_batch` | [Revocation during a write lock][assertion-163], [Correction after the ordinary writer][assertion-164], [PostgreSQL integration run][assertion-165] |
| An agent can correct a hostless tournament while preserving the null host and can undo the edit | `tournament_without_host_can_be_corrected` | [Hostless date and round correction][assertion-125] |

### [test_elo_forms.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_elo_forms.py)

7 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| Every season range is clamped to 2017. Active season starts in 2018 when possible and in 2017 when it is the only option. | `elo_dashboard_form_clamps_slider_min_to_2017`, `elo_dashboard_form_defaults_active_start_to_2018_when_available`, `elo_dashboard_form_defaults_active_start_to_2017_if_thats_only_option`, `resolve_elo_season_bounds_clamps_minimum` | [Season defaults and slider bounds][assertion-166] |
| The form exposes the limits and step sizes, accepts valid values, and identifies each invalid increment without replacing the dashboard | `elo_dashboard_form_rejects_invalid_increments`, `elo_dashboard_form_accepts_requested_increment_ranges`, `elo_dashboard_form_sets_input_steps_and_limits` | [Form attributes and submitted increments][assertion-140] |

### [test_elo_profiles.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_elo_profiles.py)

7 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| The dashboard serializes names, counts, and Elo ratings with descending ranks. Manual opt-out removes a rated profile and opt-in can retain one when other qualifications exist. | `build_dashboard_payload_returns_core_row_fields`, `build_dashboard_payload_sorts_by_elo_desc`, `build_dashboard_payload_respects_manual_opt_out`, `build_dashboard_payload_respects_manual_opt_in` | [Rankings and manual preferences][assertion-167] |
| Active seasons use the linked affiliated profiles, the schools list excludes unaffiliated entries, and excluding dino rounds displays the last affiliated season snapshot | `build_dashboard_payload_uses_affiliated_canonical_seasons_for_active_filter`, `build_dashboard_payload_shows_all_alias_group_schools_except_unaffiliated`, `build_dashboard_payload_uses_end_of_affiliation_snapshot_when_excluding_dino_rounds` | [Linked affiliations and dashboard settings][assertion-168] |

### [test_elo_runtime_ingestion.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_elo_runtime_ingestion.py)

11 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| A partially scored manual side contributes only its scored member and both scored opponents receive one rating update | `ingestion_collapses_side_to_single_speaker_when_only_one_has_speaks`, `partner_mode_updates_only_scored_partner_when_teammate_missing_speaks` | [Partially scored side and three ratings][assertion-169] |
| Imported aliases supply participant names. The linked source controls duplicate handling, the audit displays the source filename, and SQL reads stay fixed as imports grow. | `debate_source_fields_uses_prefetched_import_sources_without_extra_queries`, `ingestion_uses_imported_alias_names_and_sources` | [Batched provenance reads][assertion-170], [Ordered import sources and deduplication][assertion-171], [Rating inputs and linked identities][assertion-88], [Audit overview and detail][assertion-143] |
| Linked speakers share their canonical rating identity. The round stage drives elimination counts, and linked first seasons distinguish Pro-Am partners. | `ingestion_collapses_linked_debater_ids_before_rating`, `ingestion_marks_outrounds_from_round_stage`, `ingestion_marks_proam_partnerships_from_first_year_status_across_linked_profiles` | [Rating inputs and linked identities][assertion-88] |
| Novice events stay out of the default pipeline and enter only when requested | `ingestion_excludes_novice_tournament_by_default`, `ingestion_includes_novice_tournament_when_requested` | [Regular and novice tournament selection][assertion-87] |
| Byes and forfeits are excluded from the rated rounds even when they have a reported winner and stored speaker scores | `ingestion_skips_bye_rounds_even_when_marked_rated`, `ingestion_skips_non_debated_administrative_advances` | [Rating inputs and linked identities][assertion-88] |

### [test_elo_runtime_pipeline_cache.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_elo_runtime_pipeline_cache.py)

4 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| Repeated calculations reuse the ingestion and rating caches. Rating changes retain ingestion, display changes retain both, and the old Pro-Am request flag leaves the accepted tournament inputs unchanged. | `pipeline_result_cache_reuses_full_run`, `pipeline_cache_reuses_ingestion_when_rating_params_change`, `pipeline_cache_reuses_compute_when_only_display_filters_change`, `pipeline_normalizes_include_proam_flag_away` | [Ingestion and rating caches][assertion-172], [Linked affiliations and dashboard settings][assertion-168] |

### [test_elo_cache.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_elo_cache.py)

3 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| A dashboard round-trips by user and both settings signatures, and advancing the namespace hides prior results in the same process or another worker | `elo_cache_state_round_trip`, `elo_cache_respects_compute_and_display_signatures`, `elo_cache_invalidation_bumps_namespace_and_hides_old_entries` | [Dashboard cache in local and separate workers][assertion-173] |

### [test_forum_profiles_api.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_forum_profiles_api.py)

6 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| Forum lookup requires a configured bearer token even with a browser session and rejects booleans, zero, negative, non-numeric types, and strings | `ForumProfilesTest.authentication_and_no_browser_session_bypass`, `ForumProfilesTest.invalid_ids` | [Forum identity and private lookup][assertion-174] |
| OAuth subject and provider identify the owner. Multiple profiles contain only the public ID, name, and nullable school. Unlinked, inactive, synthetic, pending, and unclaimed records are excluded. | `ForumProfilesTest.minimal_multiple_profiles`, `ForumProfilesTest.identity_not_names_or_other_provider`, `ForumProfilesTest.unlink_inactive_and_unclaimed`, `ForumProfilesTest.nonpublic_records_excluded` | [Forum identity and private lookup][assertion-174] |

### [test_private_debater_emails_api.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_private_debater_emails_api.py)

3 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| An authorized MiT-Tab token returns the associated address or null for missing and hidden records. Requests require a valid token. | `PrivateDebaterEmailsAPITest.requires_valid_bearer_token`, `PrivateDebaterEmailsAPITest.returns_email_for_authorized_mittab_request` | [MiT-Tab contact lookup and tokens][assertion-175] |
| Invalid IDs receive a validation error and oversized input is bounded after deduplication | `PrivateDebaterEmailsAPITest.rejects_non_integer_ids` | [ID validation and maximum batch size][assertion-176] |

### [test_login_sessions.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_login_sessions.py)

7 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| Password login preserves safe destinations and offers 30-day or browser-only expiry. A login GET creates no server session and both password and OAuth posts require CSRF. | `LoginSessionsTest.password_login_expiry_choice_and_safe_destination`, `LoginSessionsTest.login_post_requires_csrf_and_get_does_not_start_oauth` | [Login, browser session, and expiry][assertion-13] |
| OAuth authorization preserves the destination and selected expiry across the callback for linked accounts | `LoginSessionsTest.first_oauth_post_and_callback_preserve_destination_and_expiry`, `LoginSessionsTest.oauth_login_signal_applies_browser_only_choice` | [OAuth start, callback, and video access][assertion-177] |
| A new worker reads the stored session without extending its expiry or issuing a replacement cookie on an ordinary request | `LoginSessionsTest.session_survives_cache_clear_and_new_store`, `LoginSessionsTest.persistent_session_policy` | [Login, browser session, and expiry][assertion-13] |
| The command loads the release environment when invoked from another working directory and accepts an explicit configuration override | `LoginSessionsTest.worker_cwd_does_not_change_default_environment_file` | [Configuration and command across working directories][assertion-178] |

### [test_claim_debater_views.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_claim_debater_views.py)

3 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| The profile claim form uses scoped school and debater search. It filters out synthetic choices and rejects their IDs on submission. | `ClaimDebaterViewsTest.claim_form_queryset_excludes_synthetic_schools_and_debaters`, `ClaimDebaterViewsTest.claim_school_autocomplete_hides_synthetic_schools_by_default`, `ClaimDebaterViewsTest.claim_debater_autocomplete_hides_synthetic_debaters_by_default` | [Profile claim form, search, and submission][assertion-179] |

### [test_generated_codes.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_generated_codes.py)

7 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| The authenticated code page is absent from navigation, generates a unique 12-character code assigned to the current user, and displays it once. Database uniqueness and the absence of an admin listing are verified. | `GeneratedCodeViewTest.generated_code_url_requires_login`, `GeneratedCodeViewTest.generated_code_url_is_not_present_in_nav`, `GeneratedCodeViewTest.post_generates_code_for_logged_in_user`, `GeneratedCodeModelTest.manager_generates_unique_codes`, `GeneratedCodeModelTest.code_field_enforces_uniqueness`, `GeneratedCodeAdminTest.generated_code_is_not_registered_in_admin` | [Generated-code route and storage][assertion-180] |
| The command exports code, username, and email in code order and reports the number of exported rows | `ExportGeneratedCodesCommandTest.command_exports_csv_with_code_user_and_email` | [Configuration and command across working directories][assertion-178] |

### [test_apdaonline.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_apdaonline.py)

5 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| The provider reads a subject, username, email, display name, and private-video role. A newly created account retains the provider permission. | `adapter_populate_user_propagates_private_video_flag`, `provider_extracts_uid_and_fields` | [Provider exchange and profile fields][assertion-181], [OAuth start, callback, and video access][assertion-177] |
| Successful OAuth authenticates the linked account, updates its private-video permission when roles change, and preserves a local user permission without an OAuth account | `apdaonline_oauth_login`, `sync_apda_permissions_grants_and_revokes_access`, `sync_apda_permissions_ignores_missing_account` | [OAuth start, callback, and video access][assertion-177] |

### [test_access.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_access.py)

4 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| Career tab-card CSV access checks the owner and linked identities, rejects other and anonymous users, and accepts an explicit debug permission | `DebaterTabCardAccessTest.requires_linked_debater_without_debug_permission`, `DebaterTabCardAccessTest.allows_owner_of_linked_alias_group`, `DebaterTabCardAccessTest.allows_user_with_debug_csv_permission`, `DebaterTabCardAccessTest.still_blocks_anonymous_users` | [Tab card and CSV controls][assertion-80] |

### [test_dark_theme.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/browser/test_dark_theme.py)

2 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| Chrome applies the saved desktop theme and the mobile system preference, tests visible text contrast on the archived page lists, and checks mobile replay and standings controls | `DarkThemeTest.dark_mode_and_text_contrast_desktop`, `DarkThemeTest.system_dark_mode_and_text_contrast_mobile` | [Desktop and mobile Chrome checks][assertion-182] |

### [test_round_amendments.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_round_amendments.py)

6 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| Round uploads add, edit, and remove ballots, judges, speaker statistics, and provenance. Failed batches roll back and elimination rounds clear speaker statistics. | `round_amendments_create_update_and_delete_round_with_related_data`, `round_amendments_clear_outround_stat_fields` | [Batch edits, out-rounds, and rollback][assertion-134] |
| Moving an import moves every linked source and ballot. Deleting it removes linked rounds and their dependent records. | `round_amendments_delete_tournament_import_removes_linked_rounds`, `round_amendments_move_import_moves_linked_rounds_and_sources` | [Move and delete imports][assertion-183] |
| Amendments create missing synthetic identities and slot-based ballot statistics and can resolve synthetic competitors to real profiles | `round_amendments_apply_synthetic_resolution`, `round_amendments_update_round_can_create_synthetic_alias_and_slot_ref_stats` | [Ballot aliases and resolution][assertion-184] |

### [test_mittab_bundle_upload_view.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_mittab_bundle_upload_view.py)

4 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| The tournament upload link and deprecated bundle page are restricted to superusers. The upload requires results and still accepts legacy files. | `superuser_can_view_upload_page_and_button`, `non_superuser_cannot_access_upload_page`, `upload_page_warns_when_results_missing`, `deprecated_upload_still_imports_legacy_bundle` | [Legacy upload and identity resolution][assertion-185] |

### [test_mittab_bundle_import.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_mittab_bundle_import.py)

10 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| Legacy competitor matching reuses exact names, prefers the matching tournament result even with a negative external ID, excludes competing synthetic matches, and creates missing synthetic competitors. Imported judge provenance uses dedicated judge records in Rust. | `import_creates_synthetic_debaters_and_alias_backed_judges`, `import_reuses_unique_exact_name_match`, `import_prefers_competitor_with_existing_tournament_result`, `import_filters_out_synthetic_competitor_matches`, `import_resolves_minus_one_exact_name_match_by_existing_tournament_result` | [Legacy upload and identity resolution][assertion-185], [Dedicated MiT-Tab judges][assertion-186] |
| A revised bundle drops omitted ballots, retains earlier ballots whose new rosters are incomplete, reuses either side when switching to a solo roster, and rejects duplicate content | `reupload_replaces_prior_bundle_rounds_missing_from_new_file`, `import_preserves_existing_round_with_incomplete_roster`, `reimport_updates_a_round_to_a_solo_side_and_reuses_the_team`, `duplicate_bundle_hash_is_rejected` | [Bundle reupload and solo rosters][assertion-187] |
| Uploading a bundle before recording results leaves the tournament unchanged | `import_requires_existing_results` | [Legacy upload and identity resolution][assertion-185] |

### [test_results_import_setup_view.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_results_import_setup_view.py)

3 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| Setup opens manual entry without a URL and opens a review for the available categories with a valid URL, deferring the fetch until review | `setup_post_redirects_without_api_url_when_no_categories`, `setup_post_redirects_with_selected_api_categories`, `setup_does_not_make_network_requests_before_review` | [Result setup and row fragments][assertion-188] |

### [test_results_import_views.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_results_import_views.py)

11 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| Setup uses the tournament request parameter. The row fragment uses the requested panel, populates the speaker position, and rejects other HTTP methods. | `setup_view_get_tournament_uses_request_parameter`, `get_new_team_form_renders_requested_form`, `get_new_team_form_rejects_non_get`, `get_new_team_form_sets_order_for_speaker` | [Result setup and row fragments][assertion-188] |
| Result entry prefills all five saved panels, accepts the submitted tournament ID, reranks current awards, corrects club standings and qualifications, and preserves historical awards | `get_form_initial_uses_database_seed_for_results`, `update_rankings_noop_for_other_season`, `update_rankings_rebuilds_coty_related_rankings`, `done_rebuilds_results_and_triggers_rankings`, `get_tournament_uses_post_parameter` | [Saved panels and current-season ranking][assertion-189], [Persisted placements and duplicate rejection][assertion-131] |
| Review stages school and debater records and uses their local identities to seed the available results | `process_step_creates_entities_from_api`, `get_form_prefills_api_initial` | [Corrected result and ballot import][assertion-190] |

### [test_import_sources.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_import_sources.py)

10 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| Refreshing a source replaces the entire payload. An unavailable directory retains its snapshots. Confirmed disappearance starts the retention window and a successful refresh resets it. | `snapshot_overwrite_fallback_and_expiry`, `directory_failure_does_not_evict_but_disappearance_starts_retention`, `successful_refresh_replaces_entire_snapshot_and_resets_disappearance` | [Snapshot replacement and retention][assertion-191] |
| Review snapshots remain immutable and scoped and incomplete chunks are rejected across workers | `review_is_immutable_scoped_and_detects_missing_chunks` | [Cross-worker review storage][assertion-192] |
| Discovery is restricted to superusers. An import can create, link, and reopen a tournament for review from its cached results while the remote source is offline. | `admin_only_discovery_and_cached_import` | [Discovery permissions and offline review][assertion-193] |
| Bulk qualification updates remove corrected or withdrawn results, preserve manual qualifications and teams, and stay within 45 queries for a 100-member roster | `bulk_qualifications_correct_corrections_and_query_budget`, `bulk_rebuild_preserves_standalone_manual_qualification` | [Qualification changes and query budget][assertion-194] |
| Tie ranks and persistence for a 32-team import each stay within their query budgets | `ranking_ties_have_bounded_queries`, `import_persistence_query_budget_for_32_teams` | [Tie ranks][assertion-195], [32-team import budget][assertion-196] |
| Saving a cached review while the source is offline preserves corrected identities on results and ballots. A one-person roster is retained and an empty roster produces a warning for the skipped ballot. | `review_save_imports_rounds_and_corrected_identity_without_network` | [Corrected result and ballot import][assertion-190] |

### [test_round_import_models.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_round_import_models.py)

14 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| The database accepts a blank division and rejects elimination sizes on prelims and sizes below two | `round_allows_nullable_division`, `round_rejects_elim_size_on_prelim_stage`, `round_rejects_small_elim_size` | [Round storage constraints][assertion-197] |
| Saving an elimination ballot clears speaker positions, speaks, and ranks. Corrections converting prelims to elimination rounds also update the stored statistic stage. | `roundstats_save_tracks_round_stage_for_outrounds`, `round_stage_change_syncs_existing_roundstats` | [Outround creation][assertion-144], [Protected journal and atomic round updates][assertion-151] |
| An alias requires an existing debater. A ballot admits one metadata record and one chair alongside ordinary judges. | `debater_alias_requires_debater`, `imported_round_metadata_is_one_to_one_with_round`, `imported_round_judge_allows_only_one_chair_per_round` | [Alias, metadata, and judge constraints][assertion-197] |
| The supported cutover starts after Django 0080. Rust preserves the earlier migration results for trusted manual ballots, blank elimination scores, and existing or backfilled prelim positions. | `round_import_migration_preserves_trusted_manual_rounds`, `outround_speaker_position_migration_clears_only_outrounds`, `imported_metadata_role_migration_backfills_only_blank_roundstats` | [Preserves corrected legacy ballots][assertion-10] |
| Database writes cannot add speaks, ranks, or a speaker position to an elimination ballot, including during a stage update | `outround_speaker_position_rule_blocks_future_positions` | [Elimination ballot write constraints][assertion-198] |
| Current forms clean markup and use the Removed fallback for an empty first name. The one-time Django name-cleanup migration and its diagnostic output precede the supported cutover. | `debater_name_sanitization_migration_cleans_existing_payloads`, `debater_name_sanitization_migration_logs_fallback_hits` | [Name cleanup through the create form][assertion-123], [Blank name fallback][assertion-130] |

### [test_create_dev_fixtures_command.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_create_dev_fixtures_command.py)

1 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| Development export sanitizes users and contact information, preserves claim and correction actor links and permission memberships, orders dependencies before their users, and leaves source records intact | `CreateDevFixturesCommandTest.command_rewrites_user_foreign_keys_to_sanitized_usernames` | [Sanitized fixture relationships][assertion-199] |

### [test_export_canonical_import_data_command.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_export_canonical_import_data_command.py)

1 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| The command filters by starting season and exports placements, links, school lookups, same-name alternatives, affiliation groups, and qualifications with the original profile paths | `ExportCanonicalImportDataCommandTest.command_exports_filtered_canonical_payload` | [Canonical export payload][assertion-200] |

### [test_rebuild_synthetic_team_names_command.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_rebuild_synthetic_team_names_command.py)

3 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| The command rebuilds full and short labels for hybrid and synthetic-only rosters, preserves canonical labels, and skips writes in dry runs | `RebuildSyntheticTeamNamesCommandTest.command_rebuilds_synthetic_team_name_and_short_name`, `RebuildSyntheticTeamNamesCommandTest.command_dry_run_does_not_save_changes`, `RebuildSyntheticTeamNamesCommandTest.command_rebuilds_synthetic_team_with_only_synthetic_debaters` | [Synthetic team names][assertion-201] |

### [test_module_imports.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_module_imports.py)

10 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| Django application and route import smoke tests correspond to constructing the Rust router and checking the archived route inventory | `APDAModuleBasicTest.apda_wsgi_import`, `APDAModuleBasicTest.apda_urls_import` | [Native router and route inventory][assertion-11] |
| Native release configuration loads for commands invoked from another directory and accepts an explicit override | `APDAModuleBasicTest.apda_settings_staging_import` | [Configuration and command across working directories][assertion-178] |
| The archived module introspection checks correspond to a native provider exchange and a complete OAuth flow | `APDAModuleBasicTest.apdaonline_adapter_attributes`, `APDAModuleBasicTest.apdaonline_provider_attributes`, `APDAModuleBasicTest.apdaonline_views_attributes` | [Provider exchange][assertion-181], [OAuth start, callback, and video access][assertion-177] |
| Search indexing, initially tested by importing the index module, updates live search results across workers | `APDAModuleBasicTest.core_search_indexes_import` | [Search reindex and runtime updates][assertion-202] |
| Native persistence and current-season rebuilds exercise the standings models covered by the archive import smoke tests | `APDAModuleBasicTest.standing_models_import_and_basic_usage` | [Season awards on result entry][assertion-189], [Online qualifications][assertion-23] |
| Templates load and compile with native filters and context | `APDAModuleBasicTest.templatetags_import` | [Shared template compilation][assertion-203] |
| The archived Django model import-export module is exercised through native admin imports and the canonical export command | `APDAModuleBasicTest.resources_import` | [Native admin import][assertion-204], [Canonical export payload][assertion-200] |

### [test_apps_and_tags.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_apps_and_tags.py)

2 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| Django app configuration and ready-hook smoke checks correspond to the native schema initialization and idempotent startup migrations | `AppsTest.core_app_config`, `AppsTest.app_ready_method` | [Native initialization and permissions][assertion-126] |

### [test_llm_proxy_view.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_llm_proxy_view.py)

25 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| The proxy requires an application-relative API path and rejects missing, external, unrelated, or malformed paths | `LLMProxyViewTest.missing_endpoint_parameter`, `LLMProxyViewTest.endpoint_not_starting_with_slash`, `LLMProxyViewTest.external_url_rejected`, `LLMProxyViewTest.non_api_path_rejected`, `LLMProxyViewTest.path_traversal_rejected` | [Proxy path validation][assertion-205] |
| The proxy wraps indented JSON in a standalone HTML response, includes the endpoint in the title, and displays markup-like JSON values as text | `LLMProxyViewTest.valid_api_endpoint_returns_html`, `LLMProxyViewTest.json_is_pretty_printed`, `LLMProxyViewTest.html_title_includes_endpoint`, `LLMProxyViewTest.json_content_escaped` | [HTML wrapper and JSON formatting][assertion-206] |
| Standings requests forward the selected season and limit from an encoded nested query | `LLMProxyViewTest.endpoint_with_query_parameters`, `LLMProxyViewTest.url_encoded_query_parameters` | [Encoded standings proxy request][assertion-207] |
| The native proxy wraps actual school rosters and team detail JSON and ignores the browsable format selector. This also covers the output of the former DRF-only lazy-response tests. | `LLMProxyViewTest.endpoint_with_format_api_query_parameter`, `LLMProxyViewTest.school_debaters_endpoint`, `LLMProxyViewTest.team_detail_endpoint_renders_lazy_api_response`, `LLMProxyViewTest.llm_proxy_uses_drf_response_data_without_rendered_content` | [School and team proxy responses][assertion-208] |
| Missing routes return an HTML error without a traceback. Markup-like characters in the endpoint remain text. | `LLMProxyViewTest.invalid_api_endpoint_returns_error`, `LLMProxyViewTest.xss_protection_in_endpoint` | [Proxy error markup][assertion-205] |
| A successful downstream response without JSON returns a readable 502 response | `LLMProxyViewTest.llm_proxy_handles_non_json_success_response` | [Non-JSON downstream response][assertion-209] |
| The recorded route tests compare crawler documentation, permissive robots rules with the sitemap address, and the OTY guide in page and JSON formats | `LLMProxyViewTest.llms_documentation_endpoint`, `LLMProxyViewTest.robots_txt_permissive`, `LLMProxyViewTest.llm_oty_explainer`, `LLMProxyViewTest.api_oty_guide_endpoint` | [Discovery and guide responses][assertion-207] |
| The proxy accepts the schema and manifest routes, forwards the approved request host, and exposes the standings through-date and scoring guide routes in the schema | `LLMProxyViewTest.llm_proxy_respects_allowed_hosts`, `LLMProxyViewTest.llm_proxy_allows_well_known_endpoints`, `LLMProxyViewTest.openapi_schema_includes_new_paths` | [Host and discovery schema][assertion-208] |

### [test_video_views.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_video_views.py)

19 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| The video directory serves the archived query shapes and applies its supported tournament and round filters, ordered newest first across pages | `VideoViewsTest.video_list_view`, `VideoViewsTest.video_search_view`, `VideoViewsTest.video_filter_by_tournament`, `VideoViewsTest.video_filter_by_round`, `VideoViewsTest.video_filter_by_debater`, `VideoViewsTest.video_ordering`, `VideoViewsTest.video_pagination` | [Video list filters and pages][assertion-210] |
| Video details expose public case information, guard restricted videos and passwords, and return 404 for a removed video | `VideoViewsTest.video_detail_view`, `VideoViewsTest.nonexistent_video_404`, `VideoViewsTest.video_permissions_all`, `VideoViewsTest.video_permissions_accounts_only`, `VideoViewsTest.video_permissions_debaters_in_round`, `VideoViewsTest.video_with_case_information`, `VideoViewsTest.video_with_password` | [Video details and permission levels][assertion-86] |
| Open details label varsity semifinals, varsity finals, novice finals, and demo rounds | `VideoViewsTest.video_different_rounds` | [Elimination and demo round details][assertion-210] |
| The random route honors round and tag filters and restricts selection according to the account’s video permission | `VideoViewsTest.video_random_redirect_respects_filters`, `VideoViewsTest.video_random_redirect_respects_account_level` | [Random selection and visibility][assertion-86] |
| The empty random route returns to the list with filters intact and displays a one-time warning | `VideoViewsTest.video_random_redirect_falls_back_to_filtered_list_when_empty`, `VideoViewsTest.video_random_no_results_shows_warning_message` | [Preserved filters and warning][assertion-210] |

### [test_result_visibility.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_result_visibility.py)

14 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| Team results are public by default. Individual hiding preserves the partner’s award without exposing the team, peer, or ballot through HTML or nested JSON, and stays scoped when other awards are added or hiding is reversed. | `results_are_public_by_default`, `one_hidden_member_preserves_partner_award_without_pairing`, `profile_apis_hide_award_and_redact_nested_team`, `hiding_is_per_result_and_reversible` | [Award privacy, redaction, and restoration][assertion-211] |
| An independently hidden speaker award leaves other divisions visible, removes an empty tournament, and can be restored | `speaker_visibility_is_independent_and_preserves_other_awards`, `standalone_hidden_speaker_result_does_not_leave_empty_tournament` | [Speaker awards by division][assertion-212] |
| Hiding suppresses standings markers and team affiliations in profile histories while preserving speaker and team standings totals | `profile_standings_keep_totals_without_hidden_markers_or_team` | [Redacted team standings][assertion-211], [Redacted speaker standings][assertion-212] |
| Only users with change permission can edit visibility. Read-only staff can inspect it, and team visibility choices are limited to its members. | `admin_form_limits_visibility_choices_to_team_members`, `admin_can_toggle_individual_team_and_speaker_results`, `regular_users_cannot_edit_visibility`, `staff_with_view_permission_can_inspect_but_not_change_visibility` | [Admin visibility choices and permissions][assertion-213] |
| Replacing a team or speaker award preserves who it is hidden from. Normal ranking rebuilds yield the same points before and after restoring public display. | `tournament_data_entry_preserves_visibility_after_replacing_results`, `hidden_results_still_count_towards_rankings` | [Result replacement and rankings][assertion-189] |
| A canonical merge reassigns both kinds of visibility settings to the retained debater, and undo reinstates them for the original record | `debater_merge_preserves_visibility` | [Merge and undo keep visibility settings][assertion-161] |

### [test_api_data_handler.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_api_data_handler.py)

19 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| Import setup keeps the normalized source URL through review. The consolidated snapshot endpoint also supports sources mounted under an explicit path. | `set_api_url_normalizes_and_persists` | [Result setup and row fragments][assertion-188], [Source URL normalization][assertion-214] |
| The snapshot client handles a forbidden response and a timeout as source unavailability, accepts a valid JSON snapshot, and rejects an empty response. The archive mocked separate API calls and displayed upstream error text. | `validate_api_connection_handles_api_error`, `validate_api_connection_handles_timeout`, `make_api_request_returns_json`, `make_api_request_handles_empty_payload` | [Snapshot request handling][assertion-214] |
| Review stages new schools and profiles, leaves existing school names intact, matches school IDs and aliases, and resolves matching older profiles when constructing the saved review | `get_new_schools_filters_existing`, `get_new_debaters_maps_by_id_and_name`, `get_new_debaters_keeps_old_matches` | [Corrected result and ballot import][assertion-190], [Staging, identity linking, and scoped cleanup][assertion-215] |
| Roster and speaker entries read external debater identifiers and use staged or existing local IDs as appropriate. A direct local ID takes precedence and unresolved entries are skipped. | `get_teams_from_api_detects_debater_id`, `get_speakers_from_api_detects_debater_id`, `find_debater_from_ref_prefers_direct_ids`, `find_debater_from_ref_supports_debater_id`, `find_debater_from_ref_uses_cached_mapping`, `find_debater_from_ref_rejects_invalid_data` | [Corrected result and ballot import][assertion-190], [Staging, identity linking, and scoped cleanup][assertion-215] |
| The source snapshot retains the teams, novice, and varsity counts, and saving review updates the applicable tournament counts | `get_debater_counts_from_api` | [Source counts][assertion-214], [Corrected result and ballot import][assertion-190] |
| Review creates temporary school and debater rows, persists approved records and their affiliations, and reuses the same local IDs when reopening the snapshot. Rust reads inserted row IDs directly from the database. | `create_schools_from_data_returns_queryset`, `create_debaters_from_data_persists_and_maps`, `link_tournament_debater_updates_session`, `create_debaters_uses_lookup_when_bulk_create_drops_ids` | [Staging, identity linking, and scoped cleanup][assertion-215] |

### [test_results_import_view.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_results_import_view.py)

16 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| The archived global cleanup helpers were unused by the application. Native review discards only submitted provisional items, preserves unrelated data, and enforces limits on the number of submitted forms. | `cleanup_temporary_debaters_removes_only_unreferenced`, `cleanup_temporary_debaters_aborts_on_large_delete`, `cleanup_temporary_schools_respects_debaters`, `cleanup_temporary_schools_aborts_on_large_delete` | [Staging, identity linking, and scoped cleanup][assertion-215], [Review form count limits][assertion-216] |
| Review stages missing rows and reuses existing identities. Pending schools have source lookups and pending profiles appear in results through their external IDs. | `seed_temporary_schools_creates_and_links`, `seed_temporary_schools_reuses_existing`, `seed_temporary_debaters_creates_and_links`, `seed_temporary_debaters_reuses_existing_match` | [Corrected result and ballot import][assertion-190], [Staging, identity linking, and scoped cleanup][assertion-215] |
| Team and speaker forms skip unresolved awards and prefill positions and scoring. The live setup uses all available categories from a source. A submitted tie remains attached to its award. | `build_team_initial_skips_incomplete_entries`, `build_speaker_initial_skips_missing_speakers`, `build_api_initial_only_uses_selected_tabs` | [Result setup and row fragments][assertion-188], [Corrected result and ballot import][assertion-190], [Staging, identity linking, and scoped cleanup][assertion-215] |
| Saving review updates valid counts and preserves stored counts when the supplied values are negative. The save requires both identity management forms. | `update_tournament_counts_from_api_updates_expected_fields`, `update_tournament_counts_from_api_ignores_negative_values`, `forms_valid_rejects_api_mode_post_without_school_debater_management_forms` | [Corrected result and ballot import][assertion-190] |
| A blank school row is ignored, and a missing name defaults to the supplied server name | `resolve_schools_skips_blank_import_rows`, `resolve_schools_uses_server_name_fallback_for_blank_name` | [Corrected result and ballot import][assertion-190] |

### [test_import_management.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_import_management.py)

7 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| The archive counts helper was unused by result entry. The native import uses the counts supplied by the snapshot and stores the tournament’s team and novice totals. | `ImportManagementHelpersTests.getters_and_counters` | [Snapshot counts][assertion-214], [Corrected result and ballot import][assertion-190] |
| External IDs and school aliases match their local records. The operator can approve new schools and profile affiliations or link pending rows to existing records, and results are saved against the resolved roster. | `ImportManagementHelpersTests.clean_keys_and_lookup_school`, `ImportManagementMutationTests.create_schools_handles_links_and_creates`, `ImportManagementMutationTests.create_debaters_creates_and_links_records`, `ImportManagementMutationTests.create_teams_still_works` | [Corrected result and ballot import][assertion-190], [Staging, identity linking, and scoped cleanup][assertion-215] |
| Result entry replaces previously stored speaker and team placements with the submitted awards and rebuilds the eligible rankings | `ImportManagementMutationTests.create_speaker_awards_resets_and_updates`, `ImportManagementMutationTests.create_team_awards_resets_results` | [Placement replacement and rankings][assertion-189], [Persisted placements and duplicate rejection][assertion-131] |

### [test_integration.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_integration.py)

21 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| Saved tournaments retain their host, and team and school profiles expose stored members, including single-speaker teams | `CoreIntegrationTest.model_creation_integration`, `CoreIntegrationTest.school_debater_relationship`, `CoreIntegrationTest.school_tournament_hosting` | [School roster and host relationships][assertion-14], [Single and paired rosters][assertion-127] |
| Tournament creation keeps an explicit manual name and host, otherwise generates a name from the host, and preserves its season for directory filtering | `CoreIntegrationTest.tournament_without_host_workflow`, `CoreIntegrationTest.tournament_season_filtering`, `ModelMethodsTest.tournament_name_auto_update`, `ModelMethodsTest.tournament_manual_name_override` | [Tournament naming and host][assertion-124], [Tournament season filter][assertion-217] |
| Team name maintenance uses school names and member initials. The profile API identifies cross-school teams as hybrids and serves the stored names and rosters of solo and partnered teams. | `CoreIntegrationTest.team_name_update_workflow`, `CoreIntegrationTest.hybrid_team_detection`, `ModelMethodsTest.team_long_name_property`, `ModelMethodsTest.team_single_debater_long_name` | [Generated full and short team names][assertion-201], [Hybrid rosters][assertion-75], [Team labels and member count][assertion-127] |
| Video creation stores the tournament and participants. The native admin label includes the tournament, season, and round. | `CoreIntegrationTest.video_tournament_relationship`, `ModelMethodsTest.video_string_representation` | [Video records and admin labels][assertion-86] |
| Profiles show normalized full names, the stored Varsity and Novice labels, and the affiliated school | `CoreIntegrationTest.debater_status_workflow`, `ModelMethodsTest.debater_name_property`, `ModelMethodsTest.debater_name_with_whitespace`, `model_field_validations` | [Profile status and associations][assertion-218], [Form submission and normalized names][assertion-123] |
| School records support both standings eligibility values, and deleting a school removes related lookups and clears the surviving debater’s school association | `ModelMethodsTest.school_included_in_oty_default`, `ModelMethodsTest.school_included_in_oty_false`, `model_managers`, `cascade_behaviors` | [School creation, lookup, and deletion][assertion-122] |

### [test_views.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_views.py)

18 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| The standings home renders. Password login opens a browser session for an authenticated user. | `ViewTestCase.home_page_loads`, `ViewTestCase.authenticated_access` | [Standings home][assertion-219], [Login, browser session, and expiry][assertion-13] |
| Public school and debater responses serialize names and links alongside their affiliations and hosting history | `ViewTestCase.school_model_methods_work`, `ViewTestCase.debater_model_methods_work`, `ViewTestCase.model_relationships`, `ModelIntegrationTest.debater_status_behavior` | [Names, links, and status][assertion-218], [Roster and hosting data][assertion-14] |
| Search matches eligible stored IDs, verifies only its candidates against the database in one query, and suppresses synthetic records and results that have been deleted since the index was loaded | `ViewTestCase.filtered_search_view_excludes_synthetic_debaters`, `ViewTestCase.filtered_search_view_disables_load_all`, `ViewTestCase.filtered_search_view_skips_missing_objects`, `ViewTestCase.filtered_search_view_resolves_debaters_by_pk_without_object_lookup` | [Search visibility and stale index rows][assertion-202] |
| Creating a school persists its settings. Removing it clears the surviving debater’s association. Tournament creation defaults to five rounds and keeps a manual name when present. | `ModelIntegrationTest.school_cascade_behavior`, `ModelIntegrationTest.tournament_defaults`, `model_creation` | [School record and deletion][assertion-122], [Tournament defaults][assertion-124] |
| Standings select the requested tab and season, expose the historical online qualifying threshold and novice tab when applicable, and recover from invalid selections. Replay binds the requested season and tab to the correct API URL. | `IndexViewTests.index_sets_online_context_for_online_season`, `IndexViewTests.index_sanitizes_inputs_and_disables_noty`, `IndexViewTests.standings_replay_view_loads` | [Season settings and replay][assertion-219] |
| ELO requires exclusive preview access and paginates ranked speakers at 50 per page with next and previous controls | `IndexViewTests.elo_dashboard_requires_exclusive_pre_access`, `IndexViewTests.elo_dashboard_paginates_rankings_50_per_page` | [ELO preview permission and pagination][assertion-220] |

### [test_tournament_views.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_tournament_views.py)

9 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| The tournament list defaults to current-season events with results, filters by the number of teams and points available, shows the winning roster and top speaker, and sorts by field size | `tournament_filter_defaults_to_current_season`, `tournament_list_view_filters_to_tournaments_with_results`, `tournament_list_columns_filters_and_sorting` | [Tournament list and metrics][assertion-217] |
| Tournament detail separates team and speaker divisions, deduplicates teams with awards in both divisions, and displays tied speaker places. Tab-card search exposes two teams with a recorded ballot when enabled for a signed-in reader. | `tournament_detail_view_builds_context`, `tournament_detail_view_builds_tab_card_search_context_when_enabled` | [Tournament awards and tab-card controls][assertion-80] |
| The normal tournament form saves valid input and returns to the tournament detail | `tournament_create_view_uses_default_form_valid` | [Tournament create and edit][assertion-221] |
| Autocomplete matches query text and offers labels with the tournament ID and season. The results-entry picker includes only tournaments that still need results. | `all_tournament_autocomplete_filters_query`, `tournament_autocomplete_only_unentered` | [Tournament lookup and results picker][assertion-217] |
| The schedule groups the current or requested season into calendar months and tournament weeks | `schedule_view_groups_by_month` | [Calendar grouping][assertion-73] |

### [test_tournament_views_legacy.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_tournament_views_legacy.py)

7 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| The public list returns reviewed tournaments and applies text and season filters. An unknown tournament detail returns 404. | `TournamentViewsTest.tournament_list_view`, `TournamentViewsTest.nonexistent_tournament_404`, `TournamentViewsTest.tournament_search_view`, `TournamentViewsTest.tournament_filter_by_season` | [Public list, filters, and missing detail][assertion-217] |
| A public tournament detail displays the saved name and the posted placements in each division | `TournamentViewsTest.tournament_detail_view`, `TournamentViewsTest.tournament_view_with_results` | [Detail after creating a tournament][assertion-221], [Saved tournament awards][assertion-80] |
| The public tournament details show individual qualification recipients | `TournamentViewsTest.tournament_with_qualifications` | [Tournament qualification display][assertion-5] |

### [test_scheduling_dashboard.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_scheduling_dashboard.py)

8 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| The scheduling dashboard requires a superuser and exposes its configuration, browser-run, and history controls | `SchedulingDashboardViewTest.superuser_can_access_dashboard`, `SchedulingDashboardViewTest.non_superuser_cannot_access_dashboard` | [Scheduler permissions, snapshots, and run history][assertion-222] |
| Uploading both CSV inputs persists the original filenames and content. The workspace endpoint returns the saved version, settings, and parsed summary. | `SchedulingDashboardViewTest.upload_csvs_saves_workspace`, `SchedulingDashboardViewTest.workspace_data_endpoint_returns_saved_snapshot` | [Scheduler permissions, snapshots, and run history][assertion-222] |
| Uploading either CSV first retains the partial workspace. Stale writes leave the newer version intact. | `SchedulingDashboardViewTest.uploading_schools_first_saves_without_dates_validation`, `SchedulingDashboardViewTest.uploading_dates_first_saves_without_schools_validation`, `SchedulingDashboardViewTest.stale_save_is_rejected` | [Partial uploads and version conflicts][assertion-223], [Scheduler permissions, snapshots, and run history][assertion-222] |
| A browser run stores the actor, completion status, best seed, and downloadable output for the active workspace version | `SchedulingDashboardViewTest.save_browser_run_creates_history_entry` | [Scheduler permissions, snapshots, and run history][assertion-222] |

### [test_scheduler_service.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_scheduler_service.py)

2 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| Default settings include the central-school two-tournament penalty. The workspace summary counts schools, dates, active dates, and scenarios. | `SchedulerServiceTest.default_settings_include_central_two_tournament_penalty`, `SchedulerServiceTest.summarize_scheduler_inputs_counts_rows` | [Scheduler permissions, snapshots, and run history][assertion-222] |

### [test_partnership_paths.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_partnership_paths.py)

6 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| Paths collapse linked identities, deduplicate alternatives, return the shortest five, and keep a single endpoint for linked representations of the same person | `paths_are_ranked_and_deduplicated_across_aliases` | [Public routes and eligible paths][assertion-224] |
| Ranked paths can share intermediate vertices and include longer loopless alternatives | `paths_can_share_vertices_and_include_longer_alternatives` | [Ranked loopless paths][assertion-225] |
| Synthetic teams, synthetic or temporary profiles, and hidden team awards cannot create public edges | `synthetic_teams_and_profiles_do_not_connect_debaters`, `redacted_partnership_and_temporary_profile_are_excluded` | [Public routes and eligible paths][assertion-224] |
| The public path page offers the Fun navigation and validates selected debaters. Autocomplete puts the exact full name ahead of prefixes and reversed names. | `partnership_paths_page_and_fun_menu_are_public`, `partnership_autocomplete_prioritizes_exact_full_name` | [Public routes and eligible paths][assertion-224] |

### [test_partnership_network.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_partnership_network.py)

5 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| The graph combines linked profiles, deduplicates attendance across results and rounds, and applies season, affiliation, and attendance filters | `network_deduplicates_tournaments_and_combines_filters` | [Network filters and axis values][assertion-226] |
| Unrecorded pairings appear in an unfiltered graph, while season filters require eligible participation and synthetic teams are excluded | `network_keeps_unrecorded_partners_but_respects_season_and_synthetic_teams` | [Public routes and eligible paths][assertion-224] |
| The public graph validates filtering and endpoint choices, and the path endpoint collapses aliases and respects its filtered graph | `network_is_public_and_validates_filters`, `network_paths_follow_filters_and_aliases` | [Network filters and axis values][assertion-226], [Public routes and eligible paths][assertion-224] |
| Axis values aggregate seasons of qualification and points across linked profiles, preserve the overall career bounds, and reflect the selected seasons | `axis_values_aggregate_aliases_and_respect_seasons` | [Network filters and axis values][assertion-226] |

### [test_partnership_stats.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_partnership_stats.py)

5 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| Shortest distances retain every diameter tie and count cumulative reach, including disconnected components | `distances_include_all_diameter_ties_and_count_cumulative_reach` | [Diameter and cumulative reach][assertion-227] |
| Shared, three-hop, and four-hop leaderboards count distinct paths without revisiting a debater | `interconnection_counts_distinct_paths_without_revisiting_debaters` | [Distinct paths by hop count][assertion-228] |
| The dashboard defers calculations to the fragment endpoint, serves a cached fragment, and signals when another request is already computing it | `stats_load_separately_and_cache_the_fragment` | [Partnership cache and authorization][assertion-229], [Concurrent fragment request][assertion-230] |
| Only a superuser with a valid CSRF token can clear the statistics cache, and the redirect displays a confirmation | `only_superuser_can_clear_stats_cache_with_csrf` | [Partnership cache and authorization][assertion-229] |
| Personal rankings combine aliases, count distinct paths for both directions, retain distance ties, and handle invalid and disconnected participants | `personal_stats_include_all_furthest_and_both_endpoint_orders` | [Personal rankings and shared paths][assertion-231] |

### [test_stats_view.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_stats_view.py)

2 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| Tournament attendance counts distinct events from ballots, team placements, and speaker placements and omits synthetic profiles | `stats_counts_tournaments_from_all_sources`, `stats_ignores_synthetic_debaters_in_tournament_attendance` | [Attendance leaderboard][assertion-232] |

### [test_speaker_position_amendments.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_speaker_position_amendments.py)

2 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| The amendment command extracts positions from JSON backups and SQL dumps, matches stored ballot identities, and leaves stored scores unchanged while generating amendments | `generate_speaker_position_amendment_document_from_raw_backup`, `generate_speaker_position_amendment_document_from_sql_dump` | [Speaker-position amendment generation][assertion-233] |

### [test_forum_deploy_config.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_forum_deploy_config.py)

3 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| Forum token rotation writes the dedicated environment file with restrictive permissions and preserves application configuration. The archive used a shared environment file. | `updates_only_integration_key_preserving_metadata` | [Forum environment rotation][assertion-234] |
| Deployment preserves configuration and the current release on invalid credentials or failed migrations, and restores the previous release after a failed health check | `missing_or_invalid_secret_never_overwrites_config`, `remote_deployment_script_handles_heredoc_and_stops_on_failure` | [Failure and rollback behavior][assertion-235] |

### [test_forms.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_forms.py)

7 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| Team editing requires two distinct members and updates autocomplete to show the named team and the selected roster | `team_form_requires_exactly_two_debaters`, `team_choice_field_uses_team_long_name` | [Team form and choice labels][assertion-236] |
| Result setup validates the import URL. Manual entry opens with a blank URL even when removed category fields are submitted. | `tournament_import_form_validates_url`, `results_import_options_ignore_removed_category_fields`, `results_import_options_allow_all_db_mode` | [Result setup and row fragments][assertion-188] |
| Round uploads reject a non-JSON filename and accept and apply a valid JSON amendment | `round_amendment_upload_form_requires_json_extension` | [Amendment upload form][assertion-134] |
| The normal tournament create form omits the external URL and saves valid tournament fields | `tournament_create_form_has_no_api_url_field` | [Tournament create form][assertion-221] |

### [test_merge_debaters.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_merge_debaters.py)

14 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| The merge request accepts a valid pair in the selected schools and stores both identities and the chosen retained profile | `merge_request_form_validation` | [Merge requests and review][assertion-237] |
| A canonical merge reassigns teams, results, ballot scores, aliases, videos, and reaffiliations, keeps a selected ELO preference, and recalculates the affected rankings | `merge_debaters_reassigns_related_records` | [Qualification details and merge guards][assertion-238], [Merge ranking effects and undo][assertion-24], [Moves aliases and ballot scores][assertion-161] |
| A request to merge a debater into the same identity is rejected | `merge_debaters_same_raises_error` | [Qualification details and merge guards][assertion-238] |
| Both ballot scores survive a merge and receive distinct score indexes. Undo restores the original owners and indexes. | `merge_debaters_reindexes_conflicting_round_stats` | [Merge ranking effects and undo][assertion-24] |
| Merging fills missing qualification details, preserves the stronger existing record, and retains older automatic qualification sources | `merge_debaters_updates_existing_qual_with_missing_details`, `merge_debaters_retains_existing_qual_details_when_present`, `merge_debaters_handles_existing_autoqual_previous_season` | [Qualification details and merge guards][assertion-238] |
| Historical points are preserved and combined when no placements support recalculation. Eligibility uses the relevant season’s threshold. | `merge_debaters_preserves_passthrough_qual_points_without_rebuild`, `merge_debaters_uses_historical_qual_bar_for_passthrough_points` | [Qualification details and merge guards][assertion-238] |
| Scoring results rebuild the retained debater’s qualification points while leaving unrelated totals intact. Rebuilding adds points qualification when earned and clears stale qualification in a non-scoring season. | `merge_debaters_recomputes_qual_points_for_merged_debater_only`, `merge_debaters_creates_points_qual_when_merged_results_cross_bar`, `merge_debaters_removes_stale_points_qual_when_recomputed_points_drop` | [Merge ranking effects and undo][assertion-24] |
| Speaker points are recalculated after a merge and other speakers shift places without losing their points | `merge_debaters_recomputes_soty_points_for_primary`, `merge_debaters_reflows_soty_places_for_other_rows` | [Merge ranking effects and undo][assertion-24] |

### [test_merge_debater_views.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_merge_debater_views.py)

6 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| The merge-request page requires login, and an authorized school administrator can submit a selected pair without preloading the roster. Autocomplete excludes archived and synthetic entries. | `merge_request_view_requires_login`, `school_admin_can_submit_merge_request`, `merge_request_page_does_not_preload_all_debaters`, `merge_debater_autocomplete_excludes_synthetic_and_old_debaters` | [Merge requests and review][assertion-237] |
| Only superusers can review and approve requests. The result records the reviewer and retains both names in the audit after removing the duplicate profile. | `non_superuser_cannot_access_review`, `superuser_can_approve_merge_request` | [Merge requests and review][assertion-237] |

### [test_admin_alias_suggestions.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_admin_alias_suggestions.py)

4 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| Alias suggestions exclude ineligible names, prioritize profiles with known seasons, and include candidates whose seasons are missing. Linking creates a group or merges existing groups. | `DebaterAliasSuggestionsViewTest.lists_potential_pairs`, `DebaterAliasSuggestionsViewTest.link_action_creates_alias_group`, `DebaterAliasSuggestionsViewTest.link_action_merges_existing_groups`, `DebaterAliasSuggestionsViewTest.missing_season_data_included_and_sorted` | [Alias suggestions and linking][assertion-239] |

### [test_templatetags_execution.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_templatetags_execution.py)

15 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| Ballot results serialize wins, losses, forfeits, and double results consistently | `TemplateTagExecutionTest.wl_filter_execution_paths` | [Ballot result labels][assertion-240] |
| For either side, ballot cards identify the opponent, its side, and the link to the team profile | `TemplateTagExecutionTest.opponent_filter_execution`, `TemplateTagExecutionTest.opponent_url_filter_execution`, `TemplateTagExecutionTest.opponent_side_filter_execution` | [Tab card and CSV controls][assertion-80] |
| The native renderer trims numeric trailing zeros and renders the expected ranges using its registered filters and template globals | `TemplateTagExecutionTest.number_filter_execution`, `TemplateTagExecutionTest.range_filter_execution` | [Numeric formatting and ranges][assertion-241] |
| School standings include the relevant debaters and named qualifications and apply the standard contribution and qualification bonus cap | `TemplateTagExecutionTest.qual_display_filter_execution`, `TemplateTagExecutionTest.qual_contribution_filter_execution`, `TemplateTagExecutionTest.relevant_debaters_filter_execution` | [School qualification display and caps][assertion-16] |
| Debater pages link the partner and school, suppress unavailable partners, and render markup-like names as text | `TemplateTagExecutionTest.partner_display_filter_execution`, `TemplateTagExecutionTest.partner_name_filter_execution`, `TemplateTagExecutionTest.partner_filters_escape_name_and_school`, `TemplateTagExecutionTest.school_filter_execution` | [Partner and school links][assertion-242], [Unavailable partner details][assertion-211] |
| The native application compiles the shared templates and exercises the filters and display values through focused rendering and page tests | `template_tag_registration`, `all_template_filters_callable` | [Shared template compilation][assertion-203], [Numeric formatting and ranges][assertion-241], [Tab card and CSV controls][assertion-80] |

### [test_focused_coverage.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_focused_coverage.py)

11 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| Site settings can be created, read, and changed, use unique keys, and display the key and value together in the admin list | `FocusedCoverageTest.site_setting_methods` | [Site setting forms][assertion-129] |
| Debater profiles render full names and status and the public school and team endpoints expose stored memberships | `FocusedCoverageTest.debater_edge_cases`, `FocusedCoverageTest.school_relationships`, `FocusedCoverageTest.team_debater_relationships` | [Names, school, and status][assertion-218], [Team and member links][assertion-127] |
| Tournament creation keeps a manual name and otherwise derives the display name from the school | `FocusedCoverageTest.tournament_edge_cases` | [Tournament name generation][assertion-124] |
| Video creation and detail retain its participants, tournament, round, metadata, and profile link | `FocusedCoverageTest.video_model_comprehensive` | [Video storage and labels][assertion-86] |
| Saving results persists placements, points flags, and tournament and participant associations. Invalid or conflicting submissions roll back. | `FocusedCoverageTest.result_models_comprehensive`, `FocusedCoverageTest.model_validation_and_constraints` | [Persisted placements and duplicate rejection][assertion-131], [Stored result flags and associations][assertion-189] |
| School, debater, and tournament directory and admin records support querying the stored models. Native admin and shell commands load and export their records. | `FocusedCoverageTest.model_managers_and_querysets`, `FocusedCoverageTest.admin_basic_functionality`, `FocusedCoverageTest.resources_module` | [Admin model lists and forms][assertion-147], [Tournament model query through directory][assertion-217], [Native model export][assertion-200] |

### [test_utils_generics.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_utils_generics.py)

10 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| Public pages accept ordinary visitors. Protected records check the applicable model permission, and edit controls follow the current user’s access. | `custom_mixin_allows_public_view_without_permission_check`, `custom_mixin_delegates_permission_check`, `custom_mixin_builds_permission_from_model`, `custom_mixin_merges_buttons_into_context` | [Model permissions][assertion-243], [Tournament editing permission][assertion-221], [Standings markers, ranks, and seasons][assertion-219] |
| Standings tables display populated markers with their tournament links, leave empty markers blank, prefix tied places, and render decimal point totals | `marker_column_renders_when_marker_present`, `marker_column_suppresses_empty_markers`, `place_column_formats_ties`, `points_column_returns_decimal_string` | [Standings markers, ranks, and seasons][assertion-219] |
| Season labels show the display year span in the standings and tournament views | `season_column_prefers_display_methods` | [Standings markers, ranks, and seasons][assertion-219], [Tournament season label][assertion-124] |
| Public, account-only, and participant-restricted video permission levels are enforced at detail and random selection | `permission_utility` | [Video permissions][assertion-86] |

### [test_utility_coverage.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_utility_coverage.py)

6 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| Same-host tournament suffixes count entries before the requested date. Entering a manual name overrides automatic naming. | `points_tournaments_increment_suffix_for_same_host`, `manual_name_overrides_generated_name`, `suffix_counts_only_previous_tournaments` | [Naming and backdated tournaments][assertion-124] |
| A Nationals event uses the automatic suffix and disables ordinary scoring flags. Rankings also skip non-scoring results. | `special_qual_type_applies_suffix_and_flags`, `tournament_point_helpers_respect_flags` | [Nationals name and scoring flags][assertion-124], [Scoring and non-scoring results][assertion-20] |
| The tournament page formats the numeric season as a year span | `get_season_display_formats_numeric_seasons` | [Season display][assertion-124] |

### [test_utils_execution.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_utils_execution.py)

5 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| Tab cards count both sides’ wins and include each participant’s recorded speaker data. With no ballots, the public payload has an empty record and an empty card, and missing team IDs are rejected. | `get_record_counts_government_and_opposition_wins`, `get_record_returns_empty_string_without_rounds`, `get_tab_card_data_returns_stats_for_each_debater`, `get_tab_card_data_returns_none_for_missing_team`, `get_tab_card_data_returns_none_without_rounds` | [Tab card and CSV controls][assertion-80], [Missing team response][assertion-207] |

### [test_round_utils.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_round_utils.py)

4 archived functions.

| Behavior | Archived functions | Native assertions |
| --- | --- | --- |
| The career card counts wins on both sides, returns the matching ballot and speaker fields, and omits cards and records when no rounds are recorded | `RoundUtilityTests.get_record_counts_wins_for_both_sides`, `RoundUtilityTests.get_tab_card_data_returns_round_and_stats`, `RoundUtilityTests.tab_card_data_returns_none_when_no_rounds`, `RoundUtilityTests.get_record_returns_empty_string_without_rounds` | [Tab card and CSV controls][assertion-80] |

## Archive inventory

<details>
<summary>Archived files and corresponding Rust tests</summary>

The links identify the Rust tests used for review of each archived file. The counts are the number of Python test functions before parameterization.

| Archived source | Functions | Rust references |
| --- | ---: | --- |
| [tests/browser/test_dark_theme.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/browser/test_dark_theme.py) | 2 | [browser.rs][rust-test-1] |
| [tests/integration/test_admin_alias_suggestions.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_admin_alias_suggestions.py) | 4 | [people.rs][rust-test-2] |
| [tests/integration/test_admin_tools.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_admin_tools.py) | 22 | [synthetic.rs][rust-test-3], [workflows.rs][rust-test-14], [people.rs][rust-test-2], [maintenance.rs][rust-test-28] |
| [tests/integration/test_admin_tournament_pipeline_audit.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_admin_tournament_pipeline_audit.py) | 12 | [tournament_audit.rs][rust-test-5] |
| [tests/integration/test_agent_corrections.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_agent_corrections.py) | 20 | [agent.rs][rust-test-6], [record_workflows.rs][rust-test-47], [elo/ingestion/tests.rs][rust-test-31] |
| [tests/integration/test_api_views.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_api_views.py) | 23 | [people.rs][rust-test-2], [editorial.rs][rust-test-7], [fixture_http.rs][rust-test-8], [query_budgets.rs][rust-test-9], [http.rs][rust-test-10] |
| [tests/integration/test_bp_autoquals.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_bp_autoquals.py) | 11 | [qualification.rs][rust-test-11], [agent.rs][rust-test-6], [live.rs][rust-test-12], [migrations.rs][rust-test-13] |
| [tests/integration/test_claim_debater_views.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_claim_debater_views.py) | 3 | [workflows.rs][rust-test-14] |
| [tests/integration/test_debater_views.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_debater_views.py) | 26 | [people.rs][rust-test-2], [statistics.rs][rust-test-15], [partnership.rs][rust-test-16] |
| [tests/integration/test_doty.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_doty.py) | 16 | [statistics.rs][rust-test-15], [doty/tests.rs][rust-test-17], [query_budgets.rs][rust-test-9] |
| [tests/integration/test_forum_profiles_api.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_forum_profiles_api.py) | 6 | [people.rs][rust-test-2] |
| [tests/integration/test_immaculate_grid_views.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_immaculate_grid_views.py) | 39 | [grid.rs][rust-test-18], [agent.rs][rust-test-6], [immaculate/tests.rs][rust-test-19], [immaculate/catalog/tests.rs][rust-test-20], [immaculate/practice/tests.rs][rust-test-21] |
| [tests/integration/test_import_management.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_import_management.py) | 7 | [tournament_audit.rs][rust-test-5] |
| [tests/integration/test_integration.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_integration.py) | 21 | [editorial.rs][rust-test-7], [people.rs][rust-test-2], [videos.rs][rust-test-22], [fixture_http.rs][rust-test-8] |
| [tests/integration/test_llm_proxy_view.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_llm_proxy_view.py) | 25 | [http.rs][rust-test-10], [fixture_http.rs][rust-test-8] |
| [tests/integration/test_login_sessions.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_login_sessions.py) | 7 | [workflows.rs][rust-test-14], [account_management.rs][rust-test-23], [runtime_configuration.rs][rust-test-33] |
| [tests/integration/test_merge_debater_views.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_merge_debater_views.py) | 6 | [people.rs][rust-test-2] |
| [tests/integration/test_mittab_bundle_upload_view.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_mittab_bundle_upload_view.py) | 4 | [workflows.rs][rust-test-14] |
| [tests/integration/test_private_debater_emails_api.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_private_debater_emails_api.py) | 3 | [http.rs][rust-test-10], [fixture_http.rs][rust-test-8] |
| [tests/integration/test_result_visibility.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_result_visibility.py) | 14 | [site_admin.rs][rust-test-4], [workflows.rs][rust-test-14], [agent.rs][rust-test-6] |
| [tests/integration/test_results_import_setup_view.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_results_import_setup_view.py) | 3 | [results_review.rs][rust-test-24] |
| [tests/integration/test_results_import_views.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_results_import_views.py) | 11 | [results_review.rs][rust-test-24], [workflows.rs][rust-test-14] |
| [tests/integration/test_scheduling_dashboard.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_scheduling_dashboard.py) | 8 | [workflows.rs][rust-test-14], [scheduling/tests.rs][rust-test-25] |
| [tests/integration/test_school_admin_security.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_school_admin_security.py) | 32 | [workflows.rs][rust-test-14], [school_roles.rs][rust-test-26] |
| [tests/integration/test_school_views.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_school_views.py) | 16 | [people.rs][rust-test-2], [fixture_http.rs][rust-test-8], [query_budgets.rs][rust-test-9] |
| [tests/integration/test_speaks_statistics.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_speaks_statistics.py) | 40 | [speaks_statistics.rs][rust-test-27], [admin/speaks/distribution/tests.rs][rust-test-45], [query_budgets.rs][rust-test-9] |
| [tests/integration/test_standings_replay.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_standings_replay.py) | 8 | [statistics.rs][rust-test-15], [browser.rs][rust-test-1], [fixture_http.rs][rust-test-8] |
| [tests/integration/test_team_views.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_team_views.py) | 13 | [people.rs][rust-test-2], [statistics.rs][rust-test-15], [fixture_http.rs][rust-test-8] |
| [tests/integration/test_tournament_views.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_tournament_views.py) | 9 | [editorial.rs][rust-test-7], [statistics.rs][rust-test-15], [fixture_http.rs][rust-test-8] |
| [tests/integration/test_tournament_views_legacy.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_tournament_views_legacy.py) | 7 | [editorial.rs][rust-test-7], [results_review.rs][rust-test-24], [fixture_http.rs][rust-test-8] |
| [tests/integration/test_urls_and_views.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_urls_and_views.py) | 5 | [fixture_http.rs][rust-test-8], [http.rs][rust-test-10] |
| [tests/integration/test_video_views.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_video_views.py) | 19 | [videos.rs][rust-test-22], [browser.rs][rust-test-1] |
| [tests/integration/test_views.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/integration/test_views.py) | 18 | [people.rs][rust-test-2], [workflows.rs][rust-test-14], [fixture_http.rs][rust-test-8] |
| [tests/unit/test_access.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_access.py) | 4 | [statistics.rs][rust-test-15] |
| [tests/unit/test_additional_models.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_additional_models.py) | 20 | [editorial.rs][rust-test-7], [videos.rs][rust-test-22], [maintenance.rs][rust-test-28], [migrations.rs][rust-test-13] |
| [tests/unit/test_additional_utils.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_additional_utils.py) | 0 | Zero archived test functions. |
| [tests/unit/test_admin.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_admin.py) | 12 | [site_admin.rs][rust-test-4], [tournament_audit.rs][rust-test-5] |
| [tests/unit/test_advanced_models.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_advanced_models.py) | 0 | Zero archived test functions. |
| [tests/unit/test_apdaonline.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_apdaonline.py) | 5 | [workflows.rs][rust-test-14], [people.rs][rust-test-2], [oauth/provider/tests.rs][rust-test-48] |
| [tests/unit/test_api_data_handler.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_api_data_handler.py) | 19 | [results_review.rs][rust-test-24], [workflows.rs][rust-test-14], [live.rs][rust-test-12] |
| [tests/unit/test_api_serializers.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_api_serializers.py) | 5 | [fixture_http.rs][rust-test-8], [http.rs][rust-test-10] |
| [tests/unit/test_apps_and_tags.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_apps_and_tags.py) | 2 | [web/tests.rs][rust-test-29], [statistics.rs][rust-test-15] |
| [tests/unit/test_create_dev_fixtures_command.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_create_dev_fixtures_command.py) | 1 | [fixture_http.rs][rust-test-8] |
| [tests/unit/test_database.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_database.py) | 9 | [migrations.rs][rust-test-13], [site_admin.rs][rust-test-4], [tournament_audit.rs][rust-test-5], [people.rs][rust-test-2] |
| [tests/unit/test_elo_cache.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_elo_cache.py) | 3 | [elo/tests.rs][rust-test-30], [elo/ingestion/tests.rs][rust-test-31], [workflows.rs][rust-test-14] |
| [tests/unit/test_elo_forms.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_elo_forms.py) | 7 | [workflows.rs][rust-test-14] |
| [tests/unit/test_elo_profiles.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_elo_profiles.py) | 7 | [workflows.rs][rust-test-14], [elo/ingestion/tests.rs][rust-test-31] |
| [tests/unit/test_elo_runtime_ingestion.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_elo_runtime_ingestion.py) | 11 | [elo/ingestion/tests.rs][rust-test-31], [workflows.rs][rust-test-14], [query_budgets.rs][rust-test-9], [tournament_audit.rs][rust-test-5] |
| [tests/unit/test_elo_runtime_pipeline_cache.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_elo_runtime_pipeline_cache.py) | 4 | [elo/tests.rs][rust-test-30], [elo/ingestion/tests.rs][rust-test-31], [workflows.rs][rust-test-14] |
| [tests/unit/test_export_canonical_import_data_command.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_export_canonical_import_data_command.py) | 1 | [maintenance.rs][rust-test-28] |
| [tests/unit/test_focused_coverage.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_focused_coverage.py) | 11 | [editorial.rs][rust-test-7], [people.rs][rust-test-2], [videos.rs][rust-test-22], [migrations.rs][rust-test-13] |
| [tests/unit/test_forms.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_forms.py) | 7 | [people.rs][rust-test-2], [editorial.rs][rust-test-7], [tournament_audit.rs][rust-test-5], [results_review.rs][rust-test-24] |
| [tests/unit/test_forum_deploy_config.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_forum_deploy_config.py) | 3 | [deployment.rs][rust-test-32], [runtime_configuration.rs][rust-test-33] |
| [tests/unit/test_generated_codes.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_generated_codes.py) | 7 | [account_management.rs][rust-test-23], [fixture_http.rs][rust-test-8], [runtime_configuration.rs][rust-test-33] |
| [tests/unit/test_immaculate_grid.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_immaculate_grid.py) | 21 | [immaculate/generate/tests.rs][rust-test-34], [immaculate/scoring/tests.rs][rust-test-35], [immaculate/catalog/tests.rs][rust-test-20], [immaculate/tests.rs][rust-test-19] |
| [tests/unit/test_import_sources.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_import_sources.py) | 10 | [tournament_import/source/tests.rs][rust-test-36], [results_review.rs][rust-test-24], [query_budgets.rs][rust-test-9] |
| [tests/unit/test_live_results.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_live_results.py) | 27 | [live.rs][rust-test-12], [live/tests.rs][rust-test-37], [live/shared/tests.rs][rust-test-38], [live/snapshots/tests.rs][rust-test-39], [query_budgets.rs][rust-test-9] |
| [tests/unit/test_merge_debaters.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_merge_debaters.py) | 14 | [agent.rs][rust-test-6], [people.rs][rust-test-2], [workflows.rs][rust-test-14] |
| [tests/unit/test_mittab_bundle_import.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_mittab_bundle_import.py) | 10 | [workflows.rs][rust-test-14], [results_review.rs][rust-test-24], [tournament_import/bundle/tests.rs][rust-test-40] |
| [tests/unit/test_model_coverage.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_model_coverage.py) | 17 | [editorial.rs][rust-test-7], [people.rs][rust-test-2], [videos.rs][rust-test-22], [migrations.rs][rust-test-13] |
| [tests/unit/test_models.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_models.py) | 26 | [migrations.rs][rust-test-13], [tournament_audit.rs][rust-test-5], [editorial.rs][rust-test-7], [people.rs][rust-test-2] |
| [tests/unit/test_module_imports.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_module_imports.py) | 10 | [web/tests.rs][rust-test-29], [runtime_configuration.rs][rust-test-33] |
| [tests/unit/test_partnership_network.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_partnership_network.py) | 5 | [partnership.rs][rust-test-16] |
| [tests/unit/test_partnership_paths.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_partnership_paths.py) | 6 | [partnership.rs][rust-test-16] |
| [tests/unit/test_partnership_stats.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_partnership_stats.py) | 5 | [partnership.rs][rust-test-16] |
| [tests/unit/test_pipeline_tournament_filters.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_pipeline_tournament_filters.py) | 5 | [elo/ingestion/tests.rs][rust-test-31] |
| [tests/unit/test_points_utils.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_points_utils.py) | 5 | [points/tests.rs][rust-test-41], [maintenance.rs][rust-test-28], [live.rs][rust-test-12] |
| [tests/unit/test_rankings_utils.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_rankings_utils.py) | 35 | [maintenance.rs][rust-test-28], [standings/tests.rs][rust-test-42], [agent.rs][rust-test-6], [live.rs][rust-test-12], [statistics.rs][rust-test-15], [query_budgets.rs][rust-test-9] |
| [tests/unit/test_rebuild_synthetic_team_names_command.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_rebuild_synthetic_team_names_command.py) | 3 | [maintenance.rs][rust-test-28] |
| [tests/unit/test_results_import_view.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_results_import_view.py) | 16 | [results_review.rs][rust-test-24], [workflows.rs][rust-test-14], [query_budgets.rs][rust-test-9] |
| [tests/unit/test_round_amendments.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_round_amendments.py) | 6 | [tournament_audit.rs][rust-test-5], [workflows.rs][rust-test-14], [agent.rs][rust-test-6] |
| [tests/unit/test_round_import_models.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_round_import_models.py) | 14 | [tournament_audit.rs][rust-test-5], [speaker_positions.rs][rust-test-43], [migrations.rs][rust-test-13] |
| [tests/unit/test_round_utils.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_round_utils.py) | 4 | [statistics.rs][rust-test-15] |
| [tests/unit/test_scheduler_service.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_scheduler_service.py) | 2 | [scheduling/inputs/tests.rs][rust-test-44], [scheduling/tests.rs][rust-test-25], [workflows.rs][rust-test-14] |
| [tests/unit/test_school_admin.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_school_admin.py) | 25 | [workflows.rs][rust-test-14], [school_roles.rs][rust-test-26], [people.rs][rust-test-2] |
| [tests/unit/test_school_views_visibility.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_school_views_visibility.py) | 2 | [people.rs][rust-test-2] |
| [tests/unit/test_speaker_position_amendments.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_speaker_position_amendments.py) | 2 | [speaker_positions.rs][rust-test-43] |
| [tests/unit/test_speaks_distributions.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_speaks_distributions.py) | 2 | [admin/speaks/distribution/tests.rs][rust-test-45], [speaks_statistics.rs][rust-test-27] |
| [tests/unit/test_stats_view.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_stats_view.py) | 2 | [statistics.rs][rust-test-15] |
| [tests/unit/test_team_utils.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_team_utils.py) | 7 | [tournament_import/identity/tests.rs][rust-test-46], [videos.rs][rust-test-22] |
| [tests/unit/test_templatetags.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_templatetags.py) | 0 | Zero archived test functions. |
| [tests/unit/test_templatetags_execution.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_templatetags_execution.py) | 15 | [web/tests.rs][rust-test-29], [statistics.rs][rust-test-15], [live.rs][rust-test-12] |
| [tests/unit/test_utility_coverage.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_utility_coverage.py) | 6 | [editorial.rs][rust-test-7], [maintenance.rs][rust-test-28], [points/tests.rs][rust-test-41] |
| [tests/unit/test_utils.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_utils.py) | 0 | Zero archived test functions. |
| [tests/unit/test_utils_execution.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_utils_execution.py) | 5 | [maintenance.rs][rust-test-28], [statistics.rs][rust-test-15], [tournament_audit.rs][rust-test-5] |
| [tests/unit/test_utils_generics.py](https://github.com/MIT-Tab/black-rod/blob/58199652/tests/unit/test_utils_generics.py) | 10 | [site_admin.rs][rust-test-4], [workflows.rs][rust-test-14], [editorial.rs][rust-test-7], [fixture_http.rs][rust-test-8] |

</details>

[rust-test-1]: fixture_http/browser.rs
[rust-test-2]: fixture_http/people.rs
[rust-test-3]: fixture_http/synthetic.rs
[rust-test-4]: fixture_http/site_admin.rs
[rust-test-5]: fixture_http/tournament_audit.rs
[rust-test-6]: fixture_http/agent.rs
[rust-test-7]: fixture_http/editorial.rs
[rust-test-8]: fixture_http.rs
[rust-test-9]: query_budgets.rs
[rust-test-10]: http.rs
[rust-test-11]: fixture_http/qualification.rs
[rust-test-12]: fixture_http/live.rs
[rust-test-13]: migrations.rs
[rust-test-14]: fixture_http/workflows.rs
[rust-test-15]: fixture_http/statistics.rs
[rust-test-16]: fixture_http/partnership.rs
[rust-test-17]: ../src/doty/tests.rs
[rust-test-18]: fixture_http/grid.rs
[rust-test-19]: ../src/immaculate/tests.rs
[rust-test-20]: ../src/immaculate/catalog/tests.rs
[rust-test-21]: ../src/immaculate/practice/tests.rs
[rust-test-22]: fixture_http/videos.rs
[rust-test-23]: fixture_http/account_management.rs
[rust-test-24]: fixture_http/results_review.rs
[rust-test-25]: ../src/scheduling/tests.rs
[rust-test-26]: fixture_http/school_roles.rs
[rust-test-27]: fixture_http/speaks_statistics.rs
[rust-test-28]: fixture_http/maintenance.rs
[rust-test-29]: ../src/web/tests.rs
[rust-test-30]: ../src/elo/tests.rs
[rust-test-31]: ../src/elo/ingestion/tests.rs
[rust-test-32]: deployment.rs
[rust-test-33]: runtime_configuration.rs
[rust-test-34]: ../src/immaculate/generate/tests.rs
[rust-test-35]: ../src/immaculate/scoring/tests.rs
[rust-test-36]: ../src/tournament_import/source/tests.rs
[rust-test-37]: ../src/live/tests.rs
[rust-test-38]: ../src/live/shared/tests.rs
[rust-test-39]: ../src/live/snapshots/tests.rs
[rust-test-40]: ../src/tournament_import/bundle/tests.rs
[rust-test-41]: ../src/points/tests.rs
[rust-test-42]: ../src/standings/tests.rs
[rust-test-43]: fixture_http/speaker_positions.rs
[rust-test-44]: ../src/scheduling/inputs/tests.rs
[rust-test-45]: ../src/admin/speaks/distribution/tests.rs
[rust-test-46]: ../src/tournament_import/identity/tests.rs
[rust-test-47]: fixture_http/agent/record_workflows.rs
[rust-test-48]: ../src/oauth/provider/tests.rs

[assertion-1]: fixture_http/qualification.rs#L183
[assertion-2]: fixture_http/qualification.rs#L243
[assertion-3]: fixture_http/qualification.rs#L263
[assertion-4]: fixture_http/agent.rs#L608
[assertion-5]: fixture_http/qualification.rs#L352
[assertion-6]: fixture_http/qualification.rs#L305
[assertion-7]: fixture_http/qualification.rs#L418
[assertion-8]: fixture_http/live.rs#L298
[assertion-9]: fixture_http/qualification.rs#L463
[assertion-10]: migrations.rs#L46
[assertion-11]: fixture_http.rs#L436
[assertion-12]: http.rs#L226
[assertion-13]: fixture_http/workflows.rs#L13
[assertion-14]: fixture_http/people.rs#L397
[assertion-15]: fixture_http/people.rs#L1199
[assertion-16]: fixture_http/maintenance.rs#L406
[assertion-17]: fixture_http/maintenance.rs#L697
[assertion-18]: fixture_http/maintenance.rs#L666
[assertion-19]: ../src/standings/tests.rs#L4
[assertion-20]: fixture_http/maintenance.rs#L851
[assertion-21]: fixture_http/maintenance.rs#L987
[assertion-22]: fixture_http/maintenance.rs#L488
[assertion-23]: fixture_http/maintenance.rs#L336
[assertion-24]: fixture_http/agent.rs#L782
[assertion-25]: ../src/points/tests.rs#L92
[assertion-26]: ../src/points/tests.rs#L4
[assertion-27]: ../src/points/tests.rs#L50
[assertion-28]: ../src/points/tests.rs#L73
[assertion-29]: fixture_http/statistics.rs#L220
[assertion-30]: fixture_http/browser.rs#L277
[assertion-31]: ../src/doty/tests.rs#L95
[assertion-32]: fixture_http/statistics.rs#L8
[assertion-33]: ../src/doty/tests.rs#L148
[assertion-34]: fixture_http/statistics.rs#L145
[assertion-35]: ../src/doty/tests.rs#L217
[assertion-36]: query_budgets.rs#L421
[assertion-37]: ../src/immaculate/tests.rs#L9
[assertion-38]: ../src/immaculate/generate/tests.rs#L4
[assertion-39]: ../src/immaculate/generate/tests.rs#L63
[assertion-40]: ../src/immaculate/generate/tests.rs#L146
[assertion-41]: ../src/immaculate/generate/tests.rs#L186
[assertion-42]: ../src/immaculate/catalog/tests.rs#L162
[assertion-43]: ../src/immaculate/catalog/tests.rs#L185
[assertion-44]: ../src/immaculate/generate/tests.rs#L211
[assertion-45]: ../src/immaculate/scoring/tests.rs#L66
[assertion-46]: fixture_http/grid.rs#L570
[assertion-47]: ../src/immaculate/tests.rs#L428
[assertion-48]: fixture_http/grid.rs#L480
[assertion-49]: fixture_http/grid.rs#L247
[assertion-50]: fixture_http/grid.rs#L121
[assertion-51]: ../src/immaculate/scoring/tests.rs#L82
[assertion-52]: fixture_http/grid.rs#L196
[assertion-53]: ../src/immaculate/tests.rs#L476
[assertion-54]: fixture_http/grid.rs#L79
[assertion-55]: fixture_http/grid.rs#L324
[assertion-56]: ../src/immaculate/tests.rs#L564
[assertion-57]: ../src/immaculate/tests.rs#L23
[assertion-58]: ../src/immaculate/tests.rs#L680
[assertion-59]: ../src/immaculate/tests.rs#L179
[assertion-60]: ../src/immaculate/tests.rs#L325
[assertion-61]: ../src/immaculate/catalog/tests.rs#L60
[assertion-62]: ../src/immaculate/catalog/tests.rs#L99
[assertion-63]: ../src/immaculate/catalog/tests.rs#L128
[assertion-64]: ../src/immaculate/practice/tests.rs#L145
[assertion-65]: ../src/immaculate/practice/tests.rs#L56
[assertion-66]: ../src/immaculate/practice/tests.rs#L383
[assertion-67]: ../src/immaculate/practice/tests.rs#L315
[assertion-68]: ../src/immaculate/practice/tests.rs#L140
[assertion-69]: fixture_http/people.rs#L178
[assertion-70]: fixture_http/people.rs#L243
[assertion-71]: query_budgets.rs#L690
[assertion-72]: fixture_http/people.rs#L26
[assertion-73]: fixture_http/editorial.rs#L153
[assertion-74]: fixture_http/people.rs#L330
[assertion-75]: fixture_http/people.rs#L606
[assertion-76]: fixture_http/people.rs#L1297
[assertion-77]: fixture_http/people.rs#L118
[assertion-78]: fixture_http/people.rs#L1098
[assertion-79]: fixture_http/people.rs#L1026
[assertion-80]: fixture_http/statistics.rs#L602
[assertion-81]: fixture_http/people.rs#L526
[assertion-82]: fixture_http/statistics.rs#L464
[assertion-83]: ../src/admin/speaks/distribution/tests.rs#L4
[assertion-84]: ../src/admin/speaks/distribution/tests.rs#L16
[assertion-85]: ../src/tournament_import/identity/tests.rs#L6
[assertion-86]: fixture_http/videos.rs#L118
[assertion-87]: ../src/elo/ingestion/tests.rs#L398
[assertion-88]: ../src/elo/ingestion/tests.rs#L163
[assertion-89]: fixture_http/speaks_statistics.rs#L168
[assertion-90]: fixture_http/speaks_statistics.rs#L392
[assertion-91]: query_budgets.rs#L551
[assertion-92]: fixture_http/speaks_statistics.rs#L1030
[assertion-93]: fixture_http/speaks_statistics.rs#L444
[assertion-94]: fixture_http/speaks_statistics.rs#L518
[assertion-95]: fixture_http/speaks_statistics.rs#L533
[assertion-96]: fixture_http/speaks_statistics.rs#L588
[assertion-97]: fixture_http/speaks_statistics.rs#L639
[assertion-98]: fixture_http/speaks_statistics.rs#L698
[assertion-99]: fixture_http/speaks_statistics.rs#L812
[assertion-100]: fixture_http/speaks_statistics.rs#L886
[assertion-101]: fixture_http/speaks_statistics.rs#L915
[assertion-102]: fixture_http/speaks_statistics.rs#L967
[assertion-103]: fixture_http/speaks_statistics.rs#L1004
[assertion-104]: ../src/admin/speaks/distribution/tests.rs#L43
[assertion-105]: fixture_http/school_roles.rs#L396
[assertion-106]: fixture_http/school_roles.rs#L214
[assertion-107]: fixture_http/school_roles.rs#L38
[assertion-108]: fixture_http/school_roles.rs#L307
[assertion-109]: fixture_http/live.rs#L138
[assertion-110]: fixture_http/live.rs#L275
[assertion-111]: fixture_http/live.rs#L525
[assertion-112]: fixture_http/live.rs#L563
[assertion-113]: fixture_http/live.rs#L198
[assertion-114]: fixture_http/live.rs#L623
[assertion-115]: fixture_http/live.rs#L672
[assertion-116]: fixture_http/live.rs#L363
[assertion-117]: fixture_http/live.rs#L711
[assertion-118]: fixture_http/live.rs#L761
[assertion-119]: ../src/live/tests.rs#L104
[assertion-120]: fixture_http/live.rs#L439
[assertion-121]: fixture_http/live.rs#L840
[assertion-122]: fixture_http/site_admin.rs#L129
[assertion-123]: fixture_http/people.rs#L1712
[assertion-124]: fixture_http/editorial.rs#L664
[assertion-125]: fixture_http/agent.rs#L127
[assertion-126]: migrations.rs#L17
[assertion-127]: fixture_http/people.rs#L1899
[assertion-128]: fixture_http/tournament_audit.rs#L256
[assertion-129]: fixture_http/site_admin.rs#L775
[assertion-130]: ../src/claims/edit/tests.rs#L13
[assertion-131]: fixture_http/workflows.rs#L641
[assertion-132]: fixture_http/synthetic.rs#L118
[assertion-133]: fixture_http/synthetic.rs#L668
[assertion-134]: fixture_http/workflows.rs#L2323
[assertion-135]: fixture_http/people.rs#L1413
[assertion-136]: fixture_http/synthetic.rs#L278
[assertion-137]: fixture_http/synthetic.rs#L246
[assertion-138]: fixture_http/synthetic.rs#L546
[assertion-139]: fixture_http/synthetic.rs#L565
[assertion-140]: fixture_http/workflows.rs#L1611
[assertion-141]: fixture_http/synthetic.rs#L439
[assertion-142]: fixture_http/synthetic.rs#L176
[assertion-143]: fixture_http/tournament_audit.rs#L855
[assertion-144]: fixture_http/tournament_audit.rs#L999
[assertion-145]: fixture_http/tournament_audit.rs#L787
[assertion-146]: fixture_http/tournament_audit.rs#L475
[assertion-147]: fixture_http/site_admin.rs#L395
[assertion-148]: fixture_http/site_admin.rs#L642
[assertion-149]: fixture_http/site_admin.rs#L545
[assertion-150]: fixture_http/agent.rs#L352
[assertion-151]: fixture_http/agent/record_workflows.rs#L291
[assertion-152]: fixture_http/agent.rs#L530
[assertion-153]: fixture_http/agent/record_workflows.rs#L194
[assertion-154]: ../src/elo/ingestion/tests.rs#L93
[assertion-155]: fixture_http/agent/record_workflows.rs#L389
[assertion-156]: fixture_http/agent/record_workflows.rs#L777
[assertion-157]: fixture_http/agent/record_workflows.rs#L255
[assertion-158]: fixture_http/agent/record_workflows.rs#L545
[assertion-159]: fixture_http/agent/record_workflows.rs#L458
[assertion-160]: fixture_http/agent/record_workflows.rs#L503
[assertion-161]: fixture_http/agent/record_workflows.rs#L660
[assertion-162]: fixture_http/agent/record_workflows.rs#L801
[assertion-163]: fixture_http/agent.rs#L231
[assertion-164]: fixture_http/agent.rs#L196
[assertion-165]: fixture_http.rs#L376
[assertion-166]: fixture_http/workflows.rs#L1364
[assertion-167]: ../src/elo/ingestion/tests.rs#L317
[assertion-168]: fixture_http/workflows.rs#L1399
[assertion-169]: ../src/elo/ingestion/tests.rs#L233
[assertion-170]: query_budgets.rs#L575
[assertion-171]: ../src/elo/ingestion/tests.rs#L279
[assertion-172]: ../src/elo/ingestion/tests.rs#L430
[assertion-173]: ../src/elo/ingestion/tests.rs#L513
[assertion-174]: fixture_http/people.rs#L774
[assertion-175]: http.rs#L154
[assertion-176]: http.rs#L194
[assertion-177]: fixture_http/workflows.rs#L647
[assertion-178]: runtime_configuration.rs#L30
[assertion-179]: fixture_http/workflows.rs#L2137
[assertion-180]: fixture_http/account_management.rs#L19
[assertion-181]: ../src/oauth/provider/tests.rs#L11
[assertion-182]: fixture_http/browser.rs#L176
[assertion-183]: fixture_http/tournament_audit.rs#L570
[assertion-184]: fixture_http/tournament_audit.rs#L669
[assertion-185]: fixture_http/workflows.rs#L990
[assertion-186]: ../src/tournament_import/bundle/tests.rs#L10
[assertion-187]: fixture_http/workflows.rs#L1130
[assertion-188]: fixture_http/results_review.rs#L96
[assertion-189]: fixture_http/results_review.rs#L267
[assertion-190]: fixture_http/results_review.rs#L745
[assertion-191]: ../src/tournament_import/source/tests.rs#L66
[assertion-192]: ../src/tournament_import/source/tests.rs#L155
[assertion-193]: fixture_http/results_review.rs#L207
[assertion-194]: query_budgets.rs#L235
[assertion-195]: query_budgets.rs#L366
[assertion-196]: query_budgets.rs#L128
[assertion-197]: fixture_http/tournament_audit.rs#L99
[assertion-198]: fixture_http/tournament_audit.rs#L188
[assertion-199]: fixture_http.rs#L587
[assertion-200]: fixture_http/maintenance.rs#L10
[assertion-201]: fixture_http/maintenance.rs#L145
[assertion-202]: fixture_http/people.rs#L895
[assertion-203]: ../src/web/tests.rs#L4
[assertion-204]: fixture_http/workflows.rs#L1902
[assertion-205]: http.rs#L322
[assertion-206]: http.rs#L429
[assertion-207]: fixture_http.rs#L370
[assertion-208]: fixture_http.rs#L451
[assertion-209]: ../src/discovery/tests.rs#L4
[assertion-210]: fixture_http/videos.rs#L7
[assertion-211]: fixture_http/workflows.rs#L264
[assertion-212]: fixture_http/workflows.rs#L405
[assertion-213]: fixture_http/site_admin.rs#L16
[assertion-214]: ../src/tournament_import/source/tests.rs#L10
[assertion-215]: fixture_http/results_review.rs#L529
[assertion-216]: ../src/tournament_import/results/forms/tests.rs#L4
[assertion-217]: fixture_http/editorial.rs#L245
[assertion-218]: fixture_http/people.rs#L21
[assertion-219]: fixture_http/editorial.rs#L24
[assertion-220]: fixture_http/workflows.rs#L1276
[assertion-221]: fixture_http/editorial.rs#L516
[assertion-222]: fixture_http/workflows.rs#L810
[assertion-223]: ../src/scheduling/tests.rs#L4
[assertion-224]: fixture_http/partnership.rs#L342
[assertion-225]: ../src/partnership/graph/tests.rs#L4
[assertion-226]: fixture_http/partnership.rs#L49
[assertion-227]: ../src/partnership/stats/tests.rs#L13
[assertion-228]: ../src/partnership/stats/tests.rs#L64
[assertion-229]: fixture_http/partnership.rs#L245
[assertion-230]: ../src/partnership/stats/tests.rs#L90
[assertion-231]: fixture_http/partnership.rs#L475
[assertion-232]: fixture_http/statistics.rs#L397
[assertion-233]: fixture_http/speaker_positions.rs#L47
[assertion-234]: deployment.rs#L127
[assertion-235]: deployment.rs#L169
[assertion-236]: fixture_http/people.rs#L723
[assertion-237]: fixture_http/people.rs#L1552
[assertion-238]: fixture_http/agent.rs#L650
[assertion-239]: fixture_http/people.rs#L1484
[assertion-240]: ../src/team_profile/tests.rs#L4
[assertion-241]: ../src/web/tests.rs#L19
[assertion-242]: fixture_http/people.rs#L1835
[assertion-243]: fixture_http/site_admin.rs#L329
