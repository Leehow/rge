# ARCH-M3T T2 · 003b 旧版单测隔离记录

- 版本：`claude/arch-m3t-nav@7c5d8be4f1f2c84e05abb336a90f43fde43bc443`，工作树干净；leehowpc / Windows 11，CPU 作业，无 GPU 锁。
- 每个用例单独以 `cargo test --offline --locked -p agf-client --lib <用例名> -- --nocapture` 运行。29 个单测分别得到 **16 通过、8 常规失败（退出 101）、5 测试进程异常退出（0xc0000409）**；没有将异常退出误计为 libtest 的常规 FAILED 汇总。
- 请求 `008` 在共享 Cargo 索引同步时失败（退出 20、无 PC 作业 ID、没有启动测试）。仅对此次未启动的请求重试一次，`032` 成功，已计入 16 通过。
- `003` 的首个 panic 是跳跃瞄点无效；`004` 和 `006` 未拾取到龙；`005` 的相机目标有约 4.7 微米的跟随偏移。四例随后都在 `epaint 0.37.0/src/textures.rs:337` 因未应用的纹理增量二次 panic。`007` 没有业务断言先失败，两个各持有未消费纹理增量的 HUD 夹具在同一次清理中先后 panic。五例日志均以同一 Windows 异常退出；未观察到独立于这些 panic 的栈损坏证据。
- 原始日志和记录在 leehowpc 的作业根 `jobs/<job_id>/{run.log,lpc-run.json}`；值班目录中 `submit-results/NNN.json` 指向回传日志。以下只保留小型摘要。

| 请求 | 单独运行的用例 | PC 作业 ID | 结果 |
|---|---|---|---|
| `003` | `targeting_confirm_and_cancel_do_not_double_fire_world_click` | `20261126-124149-41447-arch-m3t-8f4dfb` | 0xc0000409（2 次 panic，1 次为纹理析构） |
| `004` | `context_menu_open_invoke_and_outside_dismiss_do_not_leak_world_click` | `20261126-124230-44826-arch-m3t-8f4dfb` | 0xc0000409（2 次 panic，1 次为纹理析构） |
| `005` | `free_text_focus_suppresses_camera_keys_and_preserves_verbatim_cjk` | `20261126-124310-50246-arch-m3t-8f4dfb` | 0xc0000409（2 次 panic，1 次为纹理析构） |
| `006` | `dpi_1440p_scaling_aligns_world_picking_and_projected_highlight_labels` | `20261126-124351-56833-arch-m3t-8f4dfb` | 0xc0000409（2 次 panic，1 次为纹理析构） |
| `007` | `native_winit_style_and_offscreen_egui_raw_inputs_match_bit_for_bit` | `20261126-124451-62058-arch-m3t-8f4dfb` | 0xc0000409（2 次 panic，2 次为纹理析构） |
| `032` | `hotbar_enters_targeting_and_cancels_on_esc_and_right_click` | `20261126-130945-35079-arch-m3t-8f4dfb` | 1 passed |
| `009` | `party_portraits_hotkeys_and_shift_multiselect` | `20261126-124632-80525-arch-m3t-8f4dfb` | 1 passed |
| `010` | `tooltip_appears_only_after_0_3s_hover_dwell` | `20261126-124754-89071-arch-m3t-8f4dfb` | 1 passed |
| `011` | `right_click_context_menu_lists_and_invokes_target_actions` | `20261126-124915-96546-arch-m3t-8f4dfb` | 1 passed |
| `012` | `controls_card_initial_toggle_and_hold_to_highlight_api` | `20261126-125016-10946-arch-m3t-8f4dfb` | 1 passed |
| `013` | `turn_based_end_turn_button_and_hotkey_trigger_backend_hook` | `20261126-125138-20687-arch-m3t-8f4dfb` | 1 passed |
| `014` | `free_text_input_sends_verbatim_and_suppresses_tactical_hotkeys` | `20261126-125259-28084-arch-m3t-8f4dfb` | 1 passed |
| `015` | `hover_sound_hooks_are_emitted_and_debounced_per_widget` | `20261126-125421-34898-arch-m3t-8f4dfb` | 1 passed |
| `016` | `dpi_scaling_at_1440p_preserves_legible_scale_and_valid_widget_bounds` | `20261126-125522-42489-arch-m3t-8f4dfb` | 1 passed |
| `017` | `nav_adapter_drives_real_agf_core_tactical_sim` | `20261126-125644-53374-arch-m3t-8f4dfb` | 1 passed |
| `018` | `hud_portrait_click_does_not_leak_to_world_and_updates_snapshot_same_tick` | `20261126-125806-60842-arch-m3t-8f4dfb` | 1 failed（纹理析构） |
| `019` | `world_ground_click_picks_and_orders_move_same_tick_zero_latency` | `20261126-125847-67078-arch-m3t-8f4dfb` | 1 failed（纹理析构） |
| `020` | `batched_world_click_uses_press_position_and_does_not_remain_held` | `20261126-125928-73124-arch-m3t-8f4dfb` | 1 failed（纹理析构） |
| `021` | `batched_hud_press_cannot_become_a_world_click_after_pointer_moves` | `20261126-130009-76812-arch-m3t-8f4dfb` | 1 failed（纹理析构） |
| `022` | `hud_hotkeys_do_not_double_fire_and_avoid_nav_binding_collisions` | `20261126-130050-80563-arch-m3t-8f4dfb` | 1 failed（纹理析构） |
| `023` | `highlight_snapshot_omits_anchors_outside_the_camera_viewport` | `20261126-130131-84288-arch-m3t-8f4dfb` | 1 failed（纹理析构） |
| `024` | `first_frame_after_dpi_change_uses_new_logical_viewport` | `20261126-130212-90189-arch-m3t-8f4dfb` | 1 failed（纹理析构） |
| `025` | `double_click_portrait_focuses_named_actor_camera` | `20261126-130253-93911-arch-m3t-8f4dfb` | 1 failed（纹理析构） |
| `026` | `demo_files_parse` | `20261126-130334-97884-arch-m3t-8f4dfb` | 1 passed |
| `027` | `remap_fades_tracks_shifted_scatter_shapes_and_keeps_static` | `20261126-130436-4708-arch-m3t-8f4dfb` | 1 passed |
| `028` | `font_coverage_covers_all_zh_cn_and_en_us_strings` | `20261126-130537-13726-arch-m3t-8f4dfb` | 1 passed |
| `029` | `string_table_locales_have_complete_key_parity` | `20261126-130640-18104-arch-m3t-8f4dfb` | 1 passed |
| `030` | `all_seven_tactical_cursor_modes_resolve_correctly` | `20261126-130741-24636-arch-m3t-8f4dfb` | 1 passed |
| `031` | `agf_view_snapshot_parses_additive_interaction_fields` | `20261126-130843-28790-arch-m3t-8f4dfb` | 1 passed |

本表只证明旧版单例结果。修复版由 runner 提交、推送后，desk 请求 `033` 执行 `cargo test --offline --locked -p agf-client --lib tactical -- --nocapture`；本记录不宣称 29/29。CPU 测试不生成渲染证据。
