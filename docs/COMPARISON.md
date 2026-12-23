# RemoteControl compared with TeamViewer, AnyDesk and RustDesk

What people expect from a remote desktop tool, checked feature by feature against what TeamViewer, AnyDesk and
RustDesk say on their own pages, and against RemoteControl's code and tests.

* **Vendor columns** say what the vendor documents, linked to the page. `paid` = only in a paid plan, add-on or the
  paid server edition; `?` = not stated on the vendor's own pages (it may still exist).
* **RemoteControl** says `yes` only when a test covers it (named in the cell, all run in CI on macOS, Windows and
  Linux unless noted) or a check was run. `partial` and `no` say what is missing.


## Summary

RemoteControl rows per group, in 2.0.1 and in 2.0.2:

| Group | 2.0.1 yes / partial / no | 2.0.2 yes / partial / no |
|---|---|---|
| Connecting | 7 / 0 / 7 | 8 / 1 / 5 |
| Control | 5 / 2 / 10 | 7 / 3 / 7 |
| Files, clipboard, chat | 5 / 1 / 2 | 5 / 1 / 2 |
| Security | 6 / 1 / 3 | 9 / 1 / 0 |
| Management | 5 / 2 / 3 | 7 / 1 / 2 |
| Platforms | 4 / 0 / 3 | 4 / 0 / 3 |
| **All 66 rows** | **32 / 6 / 28** | **40 / 7 / 19** |

Rows marked "new in 2.0.2" are new in 2.0.2; the other RemoteControl cells describe 2.0.1 as released. 2.0.2
and 2.0.1 still connect in both directions: new messages are only appended and offered after a feature exchange
(docs/PROTOCOL.md). Tested: `rc-proto msg.rs roundtrip` pins the 2.0 message numbers, and
`second_factor.rs a_viewer_that_cannot_enter_a_code_is_told_why` shows that a viewer which never answers the feature
exchange (as 2.0.1 does) is told to update when the host asks for an authenticator code. A session between the
released 2.0.1 `rc-cli` and the 2.0.2 code was tried while the features were built, but not repeated for this version of
the comparison.


## Feature by feature

| Feature | TeamViewer | AnyDesk | RustDesk | RemoteControl |
|---|---|---|---|---|
| **Connecting** | | | | |
| Connect with ID and password | yes [[1]][s1] | yes [[2]][s2] | yes [[3]][s3] | yes (tested: `auth.rs one_time_and_permanent_password`) |
| Host approves a request (no password) | yes [[4]][s4] | yes [[5]][s5] | yes [[6]][s6] | yes (tested: `auth.rs approval_accept_with_matching_sas_and_deny`) |
| Unattended access | yes, with an account [[7]][s7] | yes [[8]][s8] | yes [[6]][s6] | yes (permanent password; also at the login screen, new in 2.1.0, [SERVICE.md](SERVICE.md); tested: `auth.rs accept_modes`, `one_time_and_permanent_password`, `handover.rs`, `scripts/service`) |
| Works behind NAT, no port forwarding | yes [[1]][s1] | yes [[9]][s9] [[10]][s10] | yes [[11]][s11] | yes (relay; tested: `with_rc_relay.rs passwords_approval_video_files_chat`) |
| Direct connection in the LAN | partial, off by default, connect by IP [[12]][s12] | yes [[9]][s9] | yes, direct IP, unencrypted [[6]][s6] [[11]][s11] | yes (LAN and Tailscale, end-to-end encrypted, falls back to the relay; tested: `paths.rs direct_switch_keeps_message_order`, `falls_back_to_relay_when_direct_dies`) |
| Find computers in the LAN | ? | yes [[9]][s9] | yes [[6]][s6] | no |
| Self-hosted server | no [[13]][s13] | paid [[14]][s14] | yes [[11]][s11] | yes (`rc-relay`, Docker image; tested: `rc-relay conformance.rs`, `with_rc_relay.rs`) |
| Web client | yes [[7]][s7] | ? | partial, public preview; self-hosted with Pro [[15]][s15] [[16]][s16] | no (skipped) |
| Custom branded client | yes [[17]][s17] | paid [[18]][s18] | paid [[16]][s16] | no (skipped) |
| Reconnects after a network drop | ? | yes [[19]][s19] | yes [[20]][s20] | yes (tested: `lifecycle.rs viewer_reconnects_after_network_failure`) |
| Wake-on-LAN | yes [[17]][s17] | yes, via another AnyDesk in the LAN [[21]][s21] | partial, after LAN discovery [[6]][s6] | yes (new in 2.0.2; from a computer in the same LAN; tested: `wake.rs the_viewer_learns_the_hosts_mac_addresses`, `wake::tests::sends_every_packet_to_every_target`; not tried on real hardware) |
| Restart the remote computer and reconnect | partial, Windows only [[22]][s22] | yes [[23]][s23] | yes [[24]][s24] [[6]][s6] | partial (new in 2.0.2; the restart request, the wait and the reconnect are tested with a stand-in for the OS: `power.rs restart_waits_for_the_computer_and_reconnects`, `a_restart_that_never_comes_back_gives_up`; the OS restart call itself (`rc-media power.rs`) is not covered by a test and was not tried on a real computer for this comparison) |
| Switch sides | yes [[25]][s25] | paid [[26]][s26] [[27]][s27] | yes [[28]][s28] | no |
| Several sessions in tabs | yes [[22]][s22] | yes [[29]][s29] | yes [[30]][s30] | no (several sessions at once, one window each) |
| **Control** | | | | |
| Mouse and keyboard | yes [[17]][s17] | yes [[31]][s31] | yes [[6]][s6] | yes (tested: `video_input.rs input_needs_control_and_permissions_change_live`) |
| Multiple monitors | yes [[22]][s22] | yes [[26]][s26] | yes [[6]][s6] | yes (tested: `video_input.rs video_flows_and_displays_switch`) |
| Remote sound | yes [[22]][s22] | yes [[32]][s32] | yes [[6]][s6] | partial (macOS hosts only; tested: `audio.rs audio_only_when_enabled_and_permitted`, `captures_system_audio_when_permitted`) |
| Quality and speed settings | yes [[22]][s22] | yes [[33]][s33] | yes [[6]][s6] | yes (Speed, Balanced, Quality; tested: `video_input.rs video_flows_and_displays_switch`) |
| View only | yes [[34]][s34] | yes [[31]][s31] | yes [[6]][s6] | yes (tested: `video_input.rs input_needs_control_and_permissions_change_live`) |
| Ctrl+Alt+Del | yes [[22]][s22] | yes [[26]][s26] | yes, Windows service [[35]][s35] | partial: at the sign-in and lock screen, with "Available before login" on (new in 2.1.0; tested on a real lock screen: `scripts/service/windows.ps1`); not on the unlocked desktop |
| Send key combinations | yes [[22]][s22] | yes [[9]][s9] | ? | yes (keyboard menu per host OS (Cmd+Tab, Alt+Tab, Win+L, ...), sent as ordinary key events (`InputController.sendCombo`); tested: `input.test.ts`, `video_input.rs input_needs_control_and_permissions_change_live`) |
| Privacy screen (black screen on the host) | paid [[36]][s36] | yes [[37]][s37] | yes, Windows; macOS initial [[38]][s38] [[39]][s39] | no (skipped) |
| Block the host's mouse and keyboard | yes [[22]][s22] | yes [[31]][s31] | partial, Windows [[6]][s6] | no (skipped) |
| Lock the remote computer, now or when the session ends | yes [[22]][s22] | yes [[26]][s26] | yes [[6]][s6] [[40]][s40] | partial (new in 2.0.2; locking on request and when the last session ends is tested with a stand-in for the OS: `power.rs locks_when_the_last_session_ends`, `the_viewer_can_lock_the_computer_when_it_leaves`; the OS lock call itself (`rc-media power.rs`) is not covered by a test and was not tried on a real computer for this comparison) |
| Remote printing | paid [[41]][s41] | partial, Windows [[42]][s42] | partial, Windows [[43]][s43] | no (skipped) |
| Whiteboard, drawing on the screen | yes [[22]][s22] | yes [[44]][s44] | ? | no (skipped) |
| Voice and video call | paid [[22]][s22] [[45]][s45] | ? | partial, voice [[20]][s20] | no (skipped) |
| Session recording | yes [[22]][s22] | yes [[46]][s46] | yes [[6]][s6] | yes (new in 2.0.2; MP4 on the viewer, video only, no re-encoding; tested: `recording.rs records_the_session_to_mp4`, `a_display_switch_continues_in_a_new_file_and_disconnect_completes_it`, `mp4::tests::muxes_real_h264`; checked: a file from `records_the_session_to_mp4` reads as H.264 in ffprobe and decodes in ffmpeg without errors) |
| Screenshot of the remote screen | yes [[22]][s22] | yes [[26]][s26] | yes [[47]][s47] | yes (new in 2.0.2; PNG in full resolution; tested: `screenshot::tests::saves_under_a_free_name`, `mock::tests::screenshots_need_a_session_and_a_png`; checked in the browser mock, `docs/screenshots/session-screenshot.png`) |
| Remote terminal | paid, Windows [[48]][s48] | partial, Linux [[49]][s49] | yes [[40]][s40] | no (skipped) |
| TCP tunneling | partial, VPN on Windows [[50]][s50] | yes [[51]][s51] | yes [[6]][s6] | no (skipped) |
| **Files, clipboard, chat** | | | | |
| File transfer both ways | yes [[22]][s22] | yes [[52]][s52] | yes [[6]][s6] | yes (tested: `files_chat.rs files_both_directions_with_equal_hashes`) |
| Browse the remote files | yes [[53]][s53] | yes [[52]][s52] | yes [[54]][s54] | yes (tested: `files_chat.rs dir_listing`) |
| Transfer whole folders | yes [[55]][s55] | partial, Android [[52]][s52] | yes [[54]][s54] | no |
| Drag and drop files | partial, Windows [[56]][s56] | yes, in the file manager [[57]][s57] | ? | partial (onto the session window, to the host only; in code (`SessionWindow.tsx`), no automated test) |
| Clipboard text | yes [[22]][s22] | yes [[52]][s52] | yes [[6]][s6] | yes (tested: `files_chat.rs clipboard_sync_both_ways_without_echo`) |
| Clipboard images | yes [[58]][s58] | ? | yes [[59]][s59] | yes (PNG; tested: `files_chat.rs clipboard_sync_both_ways_without_echo`) |
| Copy and paste files | yes [[17]][s17] | yes [[52]][s52] | yes [[60]][s60] [[43]][s43] | no |
| Chat | paid [[22]][s22] [[45]][s45] | yes [[61]][s61] | yes [[62]][s62] | yes (tested: `files_chat.rs chat_both_ways`) |
| **Security** | | | | |
| End-to-end encryption | yes [[1]][s1] | yes [[9]][s9] | yes, with a server key [[11]][s11] | yes (the relay sees no content; tested: `rc-proto replay_and_tamper`, `a_mitm_grinding_server_hellos_cannot_steer_the_viewer_sas`) |
| Brute-force protection | yes [[1]][s1] | ? | partial, one-time password [[63]][s63] | yes (tested: `auth.rs wrong_password_then_lockout`, `parallel_wrong_passwords_respect_the_limit`) |
| Verify the remote computer's identity | yes [[1]][s1] | yes [[64]][s64] | ? | yes (key pinning; tested: `lifecycle.rs host_key_pinning`) |
| Two-factor authentication for unattended access | yes, app push [[65]][s65] | yes, TOTP [[8]][s8] | yes [[20]][s20] [[59]][s59] | yes (new in 2.0.2; TOTP, "trust this device for 30 days"; a code works once, also after a restart, and wrong codes count toward the password lockout; tested: `second_factor.rs the_permanent_password_also_needs_the_code`, `a_trusted_device_skips_the_code_until_forgotten`, `a_code_works_once`, `a_used_code_stays_used_after_a_restart`, `wrong_codes_count_like_wrong_passwords`, `totp::tests::rfc_6238_vectors`) |
| Allow unattended access only from chosen devices | yes [[1]][s1] | yes [[9]][s9] | yes, IP allow list [[6]][s6] | yes (new in 2.0.2; approved devices, by key; tested: `approved_devices.rs the_permanent_password_from_a_new_device_asks_first`) |
| Permissions per session, changeable live | partial, clipboard [[58]][s58] | yes [[5]][s5] | yes [[6]][s6] [[54]][s54] | yes (tested: `video_input.rs input_needs_control_and_permissions_change_live`) |
| Permission profiles | yes [[34]][s34] | yes [[31]][s31] | partial [[6]][s6] | partial (one default set, changeable per request; no named profiles) |
| Host sees who is connected and can end it | partial, attended sessions [[66]][s66] | yes [[5]][s5] | yes [[54]][s54] | yes (tested: `sign_in.rs the_host_sees_who_the_viewer_is`, `auth.rs one_time_and_permanent_password`) |
| Log of incoming connections | yes [[17]][s17] | yes [[9]][s9] | paid [[67]][s67] | yes (new in 2.0.2; tested: `history::tests::persists_round_trip_and_clears`, `open_entries_from_a_previous_run_are_interrupted`) |
| Works without an account | partial [[4]][s4] | yes [[68]][s68] | yes [[3]][s3] | yes (there are no accounts; tested: `with_rc_relay.rs ids_presence_offline_and_check`) |
| **Management** | | | | |
| Address book | yes [[17]][s17] | yes [[68]][s68] | partial, favorites; full with Pro [[16]][s16] [[69]][s69] | yes (tested: `devices.test.ts`, `mock::tests::password_scenarios`) |
| Groups in the address book | yes [[17]][s17] | paid [[70]][s70] | paid [[69]][s69] | yes (new in 2.0.2; tested: `devices.test.ts`, `types::tests::group_names_are_trimmed_and_limited`, `mock::tests::devices_move_between_groups`) |
| Search the address book | yes [[71]][s71] | ? | paid, tag filter [[69]][s69] | yes (tested: `devices.test.ts`) |
| Online status of saved computers | yes [[72]][s72] | yes [[9]][s9] | yes [[16]][s16] | yes (tested: `lifecycle.rs relay_check_and_presence`) |
| Saved passwords | yes [[72]][s72] | yes [[8]][s8] | yes [[69]][s69] | yes (OS keychain; tested: `mock::tests::password_scenarios`) |
| History of outgoing connections | yes [[17]][s17] | yes [[73]][s73] | yes [[6]][s6] | yes (new in 2.0.2; 2.0.1 only kept the last connection per saved computer; tested: `history::tests::reconnects_and_retries_stay_one_entry`, `history.test.ts`) |
| Mass deployment | paid [[74]][s74] | paid, MSI [[27]][s27] [[75]][s75] | yes [[76]][s76] | no (skipped for now) |
| Central management console | yes [[1]][s1] | paid [[77]][s77] | paid [[67]][s67] | no (skipped, needs accounts) |
| Automatic updates | yes [[78]][s78] | yes [[79]][s79] | partial, Windows and macOS [[28]][s28] | yes (checked: the v2.0.1 release publishes `latest.json` with a signature for all six platforms, read by the app's updater with the public key in `tauri.conf.json`) |
| Command line | yes [[80]][s80] | partial, full with Advanced [[75]][s75] [[27]][s27] | yes [[3]][s3] | partial (`rc-cli` shares a screen or tests a connection, no settings; tested: `rc-cli smoke.rs`) |
| **Platforms** | | | | |
| Windows | yes [[81]][s81] | yes [[82]][s82] | yes [[3]][s3] | yes (tested: `windows_capture_sees_window`, `windows_mouse_move_lands_on_pixel`) |
| macOS | yes [[81]][s81] | yes [[82]][s82] | yes [[3]][s3] | yes (tested: `captures_main_display_when_permitted`; it needs the screen recording permission and skips itself without it, so it was also run on a Mac that has it) |
| Linux (X11) | yes [[81]][s81] | yes [[82]][s82] | yes [[3]][s3] | yes (tested: `linux_capture_sees_drawing` (Xvfb)) |
| Linux (Wayland) | partial [[81]][s81] | partial [[82]][s82] | partial [[83]][s83] | no (skipped) |
| Android | yes [[81]][s81] | yes [[82]][s82] | yes [[3]][s3] | no (skipped, mobile apps are out of scope) |
| iOS | partial, screen sharing [[17]][s17] | partial [[82]][s82] | partial [[3]][s3] | no (skipped, mobile apps are out of scope) |
| ARM (Apple silicon, Windows on ARM, Linux arm64) | yes [[81]][s81] [[84]][s84] | partial [[82]][s82] [[85]][s85] | yes [[86]][s86] | yes (checked: the v2.0.1 release ships a universal macOS build, a Windows arm64 installer and Linux aarch64 AppImage, deb and rpm) |

## Deliberately not built

* **Mobile apps (Android, iOS)**: out of scope for this desktop app.
* **Central console, custom branded client, web client**: need an account system or a hosted service, which
  RemoteControl does not have by design.
* **Mass deployment** (an installer with preset settings): packaging work per OS, for a later release.
* **Privacy screen and blocking the host's input**: need OS-specific capture exclusion and an input filter (a kernel
  or accessibility hook) on every platform, and change the capture path.
* **UAC prompts on Windows**: the sign-in and lock screen and Ctrl+Alt+Del there are shared through the service
  ([SERVICE.md](SERVICE.md)). A UAC prompt on the user's desktop still pauses the picture until someone answers it.
* **Switch sides, tabs, whiteboard, voice and video calls, remote printing, terminal, TCP tunnels, LAN discovery,
  folder transfer, files on the clipboard**: lower value for the effort; candidates for later releases.
* **Wayland**: capture needs the desktop portal and PipeWire; today a Wayland session is detected and the app explains
  how to switch to X11 (`linux_session_detection`).


## Sources

Vendor columns use only the vendors' own websites, documentation, release notes and (RustDesk) GitHub repository, read on 6 December 2026. TeamViewer's and AnyDesk's free versions are for personal use only, so `paid` there means the feature is missing from the free version or from the cheapest paid plan, as the linked page says.

1. <https://www.teamviewer.com/en/global/support/knowledge-base/teamviewer-remote/security/security-statement/>
2. <https://support.anydesk.com/docs/connect-to-a-remote-client.md>
3. <https://rustdesk.com/docs/en/client/>
4. <https://www.teamviewer.com/en/global/support/knowledge-base/teamviewer-remote/remote-control/provide-attended-remote-support/>
5. <https://support.anydesk.com/docs/accepting-the-connection.md>
6. <https://rustdesk.com/docs/en/self-host/client-configuration/advanced-settings/>
7. <https://www.teamviewer.com/en-us/global/support/knowledge-base/teamviewer-remote/remote-control/provide-unattended-remote-support/>
8. <https://support.anydesk.com/docs/unattended-access.md>
9. <https://support.anydesk.com/docs/settings.md>
10. <https://support.anydesk.com/docs/firewall.md>
11. <https://rustdesk.com/blog/rustdesk-vs-vnc/>
12. <https://www.teamviewer.com/en/global/support/knowledge-base/teamviewer-remote/remote-control/use-teamviewer-remote-in-lan/>
13. <https://www.teamviewer.com/en-us/special/logmein-alternative/>
14. <https://support.anydesk.com/docs/on-premises.md>
15. <https://rustdesk.com/web/>
16. <https://rustdesk.com/pricing/>
17. <https://www.teamviewer.com/en/products/remote/features/>
18. <https://support.anydesk.com/docs/custom-anydesk-client.md>
19. <https://support.anydesk.com/docs/error-messages.md>
20. <https://github.com/rustdesk/rustdesk/releases/tag/1.2.6>
21. <https://support.anydesk.com/docs/wake-on-lan.md>
22. <https://www.teamviewer.com/en/global/support/knowledge-base/teamviewer-remote/remote-control/remote-session-toolbar/>
23. <https://support.anydesk.com/docs/remote-restart.md>
24. <https://github.com/rustdesk/rustdesk/releases/tag/1.4.8>
25. <https://www.teamviewer.com/en/global/support/knowledge-base/teamviewer-remote/licenses/licenses-and-features/free-license-feature-overview/>
26. <https://support.anydesk.com/docs/session-settings.md>
27. <https://anydesk.com/en/pricing>
28. <https://github.com/rustdesk/rustdesk/releases/tag/1.5.0>
29. <https://support.anydesk.com/docs/keyboard-hotkeys.md>
30. <https://github.com/rustdesk/rustdesk/releases/tag/1.2.2>
31. <https://support.anydesk.com/docs/setting-up-permission-profiles.md>
32. <https://support.anydesk.com/docs/audio.md>
33. <https://support.anydesk.com/docs/display.md>
34. <https://www.teamviewer.com/en/global/support/knowledge-base/teamviewer-classic/security/best-practices/restrict-access-for-connections/>
35. <https://github.com/rustdesk/rustdesk/wiki/FAQ#how-to-insert-ctrl-alt-del>
36. <https://www.teamviewer.com/en/global/support/knowledge-base/teamviewer-remote/security/teamviewer-black-screen/>
37. <https://support.anydesk.com/docs/screen-privacy.md>
38. <https://github.com/rustdesk/rustdesk/releases/tag/1.2.0>
39. <https://github.com/rustdesk/rustdesk/releases/tag/1.4.6>
40. <https://github.com/rustdesk/rustdesk/releases/tag/1.4.1>
41. <https://www.teamviewer.com/en/global/support/knowledge-base/teamviewer-remote/remote-control/use-teamviewer-printing/>
42. <https://support.anydesk.com/docs/remote-print.md>
43. <https://github.com/rustdesk/rustdesk/releases/tag/1.3.9>
44. <https://support.anydesk.com/docs/whiteboard.md>
45. <https://www.teamviewer.com/en/global/support/knowledge-base/teamviewer-remote/licenses/licenses-and-features/business-license-feature-overview/>
46. <https://support.anydesk.com/docs/session-recording.md>
47. <https://github.com/rustdesk/rustdesk/releases/tag/1.4.0>
48. <https://www.teamviewer.com/en/global/support/knowledge-base/teamviewer-remote/remote-control/access-the-command-prompt-via-remote-terminal-connection/>
49. <https://support.anydesk.com/docs/remote-shell.md>
50. <https://www.teamviewer.com/en/global/support/knowledge-base/teamviewer-classic/remote-control/out-of-session-features/teamviewer-vpn/>
51. <https://support.anydesk.com/docs/tcp-tunneling.md>
52. <https://support.anydesk.com/docs/file-manager-and-file-transfer.md>
53. <https://dl.teamviewer.com/docs/en/v10/TeamViewer10-Manual-Remote-Control-en.pdf>
54. <https://rustdesk.com/docs/en/client/android/>
55. <https://www.teamviewer.com/en/global/support/knowledge-base/teamviewer-classic/remote-control/in-session-features/transfer-files-via-the-webclient/>
56. <https://www.teamviewer.com/en/global/support/knowledge-base/teamviewer-classic/remote-control/in-session-features/transfer-files/>
57. <https://anydesk.com/en/changelog/windows>
58. <https://www.teamviewer.com/en/global/support/knowledge-base/teamviewer-remote/remote-control/control-clipboard-sync-during-remote-support-sessions/>
59. <https://github.com/rustdesk/rustdesk/releases/tag/1.2.7>
60. <https://github.com/rustdesk/rustdesk/releases/tag/1.3.8>
61. <https://support.anydesk.com/docs/chat.md>
62. <https://rustdesk.com/blog/rustdesk-vs-teamviewer/>
63. <https://github.com/rustdesk/rustdesk/releases/tag/1.4.7>
64. <https://support.anydesk.com/docs/fingerprint.md>
65. <https://www.teamviewer.com/en/global/support/knowledge-base/teamviewer-classic/security/security-features/two-factor-authentication-for-connections/>
66. <https://www.teamviewer.com/en/global/support/knowledge-base/teamviewer-remote/security/enable-screen-sharing-indicator-for-your-remote-sessions/>
67. <https://rustdesk.com/docs/en/self-host/rustdesk-server-pro/>
68. <https://support.anydesk.com/docs/creating-and-using-an-anydesk-account.md>
69. <https://rustdesk.com/docs/en/self-host/rustdesk-server-pro/address-book/>
70. <https://support.anydesk.com/docs/address-book.md>
71. <https://www.teamviewer.com/en/global/support/knowledge-base/teamviewer-remote/devices/search-devices/>
72. <https://www.teamviewer.com/en/global/support/knowledge-base/teamviewer-classic/device-management/add-computers-and-contacts-to-your-account/>
73. <https://support.anydesk.com/docs/anydesk-overview.md>
74. <https://www.teamviewer.com/en/global/support/knowledge-base/teamviewer-remote/deployment/mass-deployment-user-guide/deploy-teamviewer-host-or-full-client-9-10/>
75. <https://support.anydesk.com/docs/command-line-interface.md>
76. <https://rustdesk.com/docs/en/self-host/client-deployment/>
77. <https://support.anydesk.com/docs/what-is-full-client-management.md>
78. <https://www.teamviewer.com/en/global/support/knowledge-base/teamviewer-remote/update/update-teamviewer/>
79. <https://support.anydesk.com/docs/update-anydesk.md>
80. <https://www.teamviewer.com/en/global/support/knowledge-base/teamviewer-remote/for-developers/command-line-parameters/>
81. <https://www.teamviewer.com/en/global/support/knowledge-base/teamviewer-remote/download-and-installation/supported-operating-systems-for-teamviewer-remote/>
82. <https://support.anydesk.com/docs/supported-operating-systems.md>
83. <https://rustdesk.com/docs/en/client/linux/>
84. <https://www.teamviewer.com/en-us/insights/apple-silicon-support/>
85. <https://anydesk.com/en/changelog/mac-os>
86. <https://rustdesk.com/blog/rustdesk-vs-anydesk/>

[s1]: https://www.teamviewer.com/en/global/support/knowledge-base/teamviewer-remote/security/security-statement/
[s2]: https://support.anydesk.com/docs/connect-to-a-remote-client.md
[s3]: https://rustdesk.com/docs/en/client/
[s4]: https://www.teamviewer.com/en/global/support/knowledge-base/teamviewer-remote/remote-control/provide-attended-remote-support/
[s5]: https://support.anydesk.com/docs/accepting-the-connection.md
[s6]: https://rustdesk.com/docs/en/self-host/client-configuration/advanced-settings/
[s7]: https://www.teamviewer.com/en-us/global/support/knowledge-base/teamviewer-remote/remote-control/provide-unattended-remote-support/
[s8]: https://support.anydesk.com/docs/unattended-access.md
[s9]: https://support.anydesk.com/docs/settings.md
[s10]: https://support.anydesk.com/docs/firewall.md
[s11]: https://rustdesk.com/blog/rustdesk-vs-vnc/
[s12]: https://www.teamviewer.com/en/global/support/knowledge-base/teamviewer-remote/remote-control/use-teamviewer-remote-in-lan/
[s13]: https://www.teamviewer.com/en-us/special/logmein-alternative/
[s14]: https://support.anydesk.com/docs/on-premises.md
[s15]: https://rustdesk.com/web/
[s16]: https://rustdesk.com/pricing/
[s17]: https://www.teamviewer.com/en/products/remote/features/
[s18]: https://support.anydesk.com/docs/custom-anydesk-client.md
[s19]: https://support.anydesk.com/docs/error-messages.md
[s20]: https://github.com/rustdesk/rustdesk/releases/tag/1.2.6
[s21]: https://support.anydesk.com/docs/wake-on-lan.md
[s22]: https://www.teamviewer.com/en/global/support/knowledge-base/teamviewer-remote/remote-control/remote-session-toolbar/
[s23]: https://support.anydesk.com/docs/remote-restart.md
[s24]: https://github.com/rustdesk/rustdesk/releases/tag/1.4.8
[s25]: https://www.teamviewer.com/en/global/support/knowledge-base/teamviewer-remote/licenses/licenses-and-features/free-license-feature-overview/
[s26]: https://support.anydesk.com/docs/session-settings.md
[s27]: https://anydesk.com/en/pricing
[s28]: https://github.com/rustdesk/rustdesk/releases/tag/1.5.0
[s29]: https://support.anydesk.com/docs/keyboard-hotkeys.md
[s30]: https://github.com/rustdesk/rustdesk/releases/tag/1.2.2
[s31]: https://support.anydesk.com/docs/setting-up-permission-profiles.md
[s32]: https://support.anydesk.com/docs/audio.md
[s33]: https://support.anydesk.com/docs/display.md
[s34]: https://www.teamviewer.com/en/global/support/knowledge-base/teamviewer-classic/security/best-practices/restrict-access-for-connections/
[s35]: https://github.com/rustdesk/rustdesk/wiki/FAQ#how-to-insert-ctrl-alt-del
[s36]: https://www.teamviewer.com/en/global/support/knowledge-base/teamviewer-remote/security/teamviewer-black-screen/
[s37]: https://support.anydesk.com/docs/screen-privacy.md
[s38]: https://github.com/rustdesk/rustdesk/releases/tag/1.2.0
[s39]: https://github.com/rustdesk/rustdesk/releases/tag/1.4.6
[s40]: https://github.com/rustdesk/rustdesk/releases/tag/1.4.1
[s41]: https://www.teamviewer.com/en/global/support/knowledge-base/teamviewer-remote/remote-control/use-teamviewer-printing/
[s42]: https://support.anydesk.com/docs/remote-print.md
[s43]: https://github.com/rustdesk/rustdesk/releases/tag/1.3.9
[s44]: https://support.anydesk.com/docs/whiteboard.md
[s45]: https://www.teamviewer.com/en/global/support/knowledge-base/teamviewer-remote/licenses/licenses-and-features/business-license-feature-overview/
[s46]: https://support.anydesk.com/docs/session-recording.md
[s47]: https://github.com/rustdesk/rustdesk/releases/tag/1.4.0
[s48]: https://www.teamviewer.com/en/global/support/knowledge-base/teamviewer-remote/remote-control/access-the-command-prompt-via-remote-terminal-connection/
[s49]: https://support.anydesk.com/docs/remote-shell.md
[s50]: https://www.teamviewer.com/en/global/support/knowledge-base/teamviewer-classic/remote-control/out-of-session-features/teamviewer-vpn/
[s51]: https://support.anydesk.com/docs/tcp-tunneling.md
[s52]: https://support.anydesk.com/docs/file-manager-and-file-transfer.md
[s53]: https://dl.teamviewer.com/docs/en/v10/TeamViewer10-Manual-Remote-Control-en.pdf
[s54]: https://rustdesk.com/docs/en/client/android/
[s55]: https://www.teamviewer.com/en/global/support/knowledge-base/teamviewer-classic/remote-control/in-session-features/transfer-files-via-the-webclient/
[s56]: https://www.teamviewer.com/en/global/support/knowledge-base/teamviewer-classic/remote-control/in-session-features/transfer-files/
[s57]: https://anydesk.com/en/changelog/windows
[s58]: https://www.teamviewer.com/en/global/support/knowledge-base/teamviewer-remote/remote-control/control-clipboard-sync-during-remote-support-sessions/
[s59]: https://github.com/rustdesk/rustdesk/releases/tag/1.2.7
[s60]: https://github.com/rustdesk/rustdesk/releases/tag/1.3.8
[s61]: https://support.anydesk.com/docs/chat.md
[s62]: https://rustdesk.com/blog/rustdesk-vs-teamviewer/
[s63]: https://github.com/rustdesk/rustdesk/releases/tag/1.4.7
[s64]: https://support.anydesk.com/docs/fingerprint.md
[s65]: https://www.teamviewer.com/en/global/support/knowledge-base/teamviewer-classic/security/security-features/two-factor-authentication-for-connections/
[s66]: https://www.teamviewer.com/en/global/support/knowledge-base/teamviewer-remote/security/enable-screen-sharing-indicator-for-your-remote-sessions/
[s67]: https://rustdesk.com/docs/en/self-host/rustdesk-server-pro/
[s68]: https://support.anydesk.com/docs/creating-and-using-an-anydesk-account.md
[s69]: https://rustdesk.com/docs/en/self-host/rustdesk-server-pro/address-book/
[s70]: https://support.anydesk.com/docs/address-book.md
[s71]: https://www.teamviewer.com/en/global/support/knowledge-base/teamviewer-remote/devices/search-devices/
[s72]: https://www.teamviewer.com/en/global/support/knowledge-base/teamviewer-classic/device-management/add-computers-and-contacts-to-your-account/
[s73]: https://support.anydesk.com/docs/anydesk-overview.md
[s74]: https://www.teamviewer.com/en/global/support/knowledge-base/teamviewer-remote/deployment/mass-deployment-user-guide/deploy-teamviewer-host-or-full-client-9-10/
[s75]: https://support.anydesk.com/docs/command-line-interface.md
[s76]: https://rustdesk.com/docs/en/self-host/client-deployment/
[s77]: https://support.anydesk.com/docs/what-is-full-client-management.md
[s78]: https://www.teamviewer.com/en/global/support/knowledge-base/teamviewer-remote/update/update-teamviewer/
[s79]: https://support.anydesk.com/docs/update-anydesk.md
[s80]: https://www.teamviewer.com/en/global/support/knowledge-base/teamviewer-remote/for-developers/command-line-parameters/
[s81]: https://www.teamviewer.com/en/global/support/knowledge-base/teamviewer-remote/download-and-installation/supported-operating-systems-for-teamviewer-remote/
[s82]: https://support.anydesk.com/docs/supported-operating-systems.md
[s83]: https://rustdesk.com/docs/en/client/linux/
[s84]: https://www.teamviewer.com/en-us/insights/apple-silicon-support/
[s85]: https://anydesk.com/en/changelog/mac-os
[s86]: https://rustdesk.com/blog/rustdesk-vs-anydesk/
