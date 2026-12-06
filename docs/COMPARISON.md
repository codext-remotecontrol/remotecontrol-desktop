# RemoteControl compared with TeamViewer, AnyDesk and RustDesk

What people expect from a remote desktop tool, checked feature by feature against what TeamViewer, AnyDesk and
RustDesk say on their own pages, and against RemoteControl's code and tests.

* **Vendor columns** say what the vendor documents, linked to the page. `paid` = only in a paid plan, add-on or the
  paid server edition; `?` = not stated on the vendor's own pages (it may still exist).
* **RemoteControl** says `yes` only when a test covers it (named in the cell, all run in CI on macOS, Windows and
  Linux unless noted) or a check was run. `partial` and `no` say what is missing.


## Summary

RemoteControl rows per group, in 2.0.1 and on this branch (2.1):

| Group | 2.0.1 yes / partial / no | 2.1 yes / partial / no |
|---|---|---|
| Connecting | 7 / 0 / 7 | 9 / 0 / 5 |
| Control | 5 / 2 / 10 | 8 / 2 / 7 |
| Files, clipboard, chat | 5 / 1 / 2 | 5 / 1 / 2 |
| Security | 6 / 1 / 3 | 9 / 1 / 0 |
| Management | 5 / 2 / 3 | 7 / 1 / 2 |
| Platforms | 4 / 0 / 3 | 4 / 0 / 3 |
| **All 66 rows** | **32 / 6 / 28** | **42 / 5 / 19** |

Rows marked "new in 2.1" were built on this branch; the other RemoteControl cells describe 2.0.1 as released. 2.1
and 2.0.1 still connect in both directions: new messages are only appended and offered after a feature exchange
(docs/PROTOCOL.md). Checked with the 2.0.1 `rc-cli` against this branch's `rc-cli` over a local `rc-relay`: host
and viewer each way stream video, and a 2.0.1 viewer that meets a host asking for an authenticator code is told to
update.


## Feature by feature

| Feature | TeamViewer | AnyDesk | RustDesk | RemoteControl |
|---|---|---|---|---|
| **Connecting** | | | | |
| Connect with ID and password | yes [[3]][s3] | yes [[10]][s10] | yes [[38]][s38] | yes (tested: `auth.rs one_time_and_permanent_password`) |
| Host approves a request (no password) | yes [[7]][s7] | yes [[11]][s11] | yes [[39]][s39] | yes (tested: `auth.rs approval_accept_with_matching_sas_and_deny`) |
| Unattended access | yes, with an account [[6]][s6] | yes [[12]][s12] | yes [[39]][s39] | yes (permanent password, launch at login; tested: `auth.rs accept_modes`) |
| Works behind NAT, no port forwarding | yes [[3]][s3] | yes [[13]][s13] | yes [[40]][s40] | yes (relay; tested: `with_rc_relay.rs passwords_approval_video_files_chat`) |
| Direct connection in the LAN | partial [[5]][s5] | yes [[13]][s13] | yes, direct IP [[39]][s39] | yes (LAN and Tailscale, end-to-end encrypted, falls back to the relay; tested: `paths.rs direct_switch_keeps_message_order`, `falls_back_to_relay_when_direct_dies`) |
| Find computers in the LAN | ? | yes [[13]][s13] | yes [[39]][s39] | no |
| Self-hosted server | ? | paid [[14]][s14] | yes [[40]][s40] | yes (`rc-relay`, Docker image; tested: `rc-relay conformance.rs`, `with_rc_relay.rs`) |
| Web client | yes [[6]][s6] | ? | paid [[41]][s41] | no (skipped) |
| Custom branded client | yes [[1]][s1] | paid [[15]][s15] | paid [[42]][s42] | no (skipped) |
| Reconnects after a network drop | ? | ? | yes [[46]][s46] | yes (tested: `lifecycle.rs viewer_reconnects_after_network_failure`) |
| Wake-on-LAN | yes [[1]][s1] | yes, via another AnyDesk in the LAN [[16]][s16] | partial [[45]][s45] | yes (new in 2.1; from a computer in the same LAN; tested: `wake.rs the_viewer_learns_the_hosts_mac_addresses`, `wake::tests::sends_every_packet_to_every_target`; not tried on real hardware) |
| Restart the remote computer and reconnect | partial [[2]][s2] | yes [[17]][s17] | yes [[47]][s47] | yes (new in 2.1; tested: `power.rs restart_waits_for_the_computer_and_reconnects`, `a_restart_that_never_comes_back_gives_up`) |
| Switch sides | paid [[2]][s2] | yes [[18]][s18] | yes [[48]][s48] | no |
| Several sessions in tabs | yes [[2]][s2] | yes [[19]][s19] | yes [[49]][s49] | no (several sessions at once, one window each) |
| **Control** | | | | |
| Mouse and keyboard | yes [[1]][s1] | yes [[20]][s20] | yes [[39]][s39] | yes (tested: `video_input.rs input_needs_control_and_permissions_change_live`) |
| Multiple monitors | yes [[2]][s2] | yes [[18]][s18] | yes [[39]][s39] | yes (tested: `video_input.rs video_flows_and_displays_switch`) |
| Remote sound | yes [[2]][s2] | yes [[21]][s21] | yes [[39]][s39] | partial (macOS hosts only; tested: `audio.rs audio_only_when_enabled_and_permitted`, `captures_system_audio_when_permitted`) |
| Quality and speed settings | yes [[2]][s2] | yes [[22]][s22] | yes [[39]][s39] | yes (Speed, Balanced, Quality; tested: `video_input.rs video_flows_and_displays_switch`) |
| View only | yes [[5]][s5] | yes [[20]][s20] | yes [[39]][s39] | yes (tested: `video_input.rs input_needs_control_and_permissions_change_live`) |
| Ctrl+Alt+Del | yes [[2]][s2] | yes [[18]][s18] | ? | partial (Windows accepts it only from a SYSTEM service, which is not shipped yet; tested: `windows_secure_attention_needs_the_service`) |
| Send key combinations | yes [[2]][s2] | yes [[13]][s13] | partial [[50]][s50] | yes (keyboard menu per host OS (Cmd+Tab, Alt+Tab, Win+L, ...), sent as ordinary key events (`InputController.sendCombo`); tested: `input.test.ts`, `video_input.rs input_needs_control_and_permissions_change_live`) |
| Privacy screen (black screen on the host) | paid [[2]][s2] | yes [[23]][s23] | yes, Windows [[50]][s50] | no (skipped) |
| Block the host's mouse and keyboard | yes [[2]][s2] | yes [[20]][s20] | yes [[39]][s39] | no (skipped) |
| Lock the remote computer, now or when the session ends | yes [[2]][s2] | yes [[18]][s18] | yes [[39]][s39] | yes (new in 2.1; tested: `power.rs locks_when_the_last_session_ends`, `the_viewer_can_lock_the_computer_when_it_leaves`) |
| Remote printing | paid [[2]][s2] | yes [[24]][s24] | partial [[51]][s51] | no (skipped) |
| Whiteboard, drawing on the screen | yes [[2]][s2] | yes [[25]][s25] | ? | no (skipped) |
| Voice and video call | paid [[2]][s2] | ? | partial, voice [[46]][s46] | no (skipped) |
| Session recording | yes [[2]][s2] | yes [[26]][s26] | yes [[39]][s39] | yes (new in 2.1; MP4 on the viewer, video only, no re-encoding; tested: `recording.rs records_the_session_to_mp4`, `a_display_switch_continues_in_a_new_file_and_disconnect_completes_it`, `mp4::tests::muxes_real_h264`; files checked with ffprobe, ffmpeg and QuickTime) |
| Screenshot of the remote screen | yes [[2]][s2] | yes [[18]][s18] | yes [[52]][s52] | yes (new in 2.1; PNG in full resolution; tested: `screenshot::tests::saves_under_a_free_name`, `mock::tests::screenshots_need_a_session_and_a_png`, checked in the browser mock) |
| Remote terminal | ? | partial, Linux [[27]][s27] | yes [[53]][s53] | no (skipped) |
| TCP tunneling | partial [[2]][s2] | yes [[28]][s28] | yes [[39]][s39] | no (skipped) |
| **Files, clipboard, chat** | | | | |
| File transfer both ways | yes [[2]][s2] | yes [[29]][s29] | yes [[39]][s39] | yes (tested: `files_chat.rs files_both_directions_with_equal_hashes`) |
| Browse the remote files | yes [[8]][s8] | yes [[29]][s29] | yes [[54]][s54] | yes (tested: `files_chat.rs dir_listing`) |
| Transfer whole folders | ? | ? | ? | no |
| Drag and drop files | partial, Windows [[8]][s8] | ? | ? | partial (onto the session window, to the host only; in code (`SessionWindow.tsx`), no automated test) |
| Clipboard text | yes [[2]][s2] | yes [[29]][s29] | yes [[39]][s39] | yes (tested: `files_chat.rs clipboard_sync_both_ways_without_echo`) |
| Clipboard images | ? | ? | ? | yes (PNG; tested: `files_chat.rs clipboard_sync_both_ways_without_echo`) |
| Copy and paste files | yes [[1]][s1] | yes [[29]][s29] | yes [[39]][s39] | no |
| Chat | paid [[2]][s2] | yes [[30]][s30] | yes [[55]][s55] | yes (tested: `files_chat.rs chat_both_ways`) |
| **Security** | | | | |
| End-to-end encryption | yes [[3]][s3] | yes [[13]][s13] | yes, with a server key [[40]][s40] | yes (the relay sees no content; tested: `rc-proto replay_and_tamper`, `a_mitm_grinding_server_hellos_cannot_steer_the_viewer_sas`) |
| Brute-force protection | yes [[3]][s3] | ? | ? | yes (tested: `auth.rs wrong_password_then_lockout`, `parallel_wrong_passwords_respect_the_limit`) |
| Verify the remote computer's identity | yes [[3]][s3] | yes [[31]][s31] | ? | yes (key pinning; tested: `lifecycle.rs host_key_pinning`) |
| Two-factor authentication for unattended access | yes, app push [[3]][s3] | yes, TOTP [[12]][s12] | yes, TOTP [[54]][s54] | yes (new in 2.1; TOTP, "trust this device for 30 days"; tested: `second_factor.rs the_permanent_password_also_needs_the_code`, `a_trusted_device_skips_the_code_until_forgotten`, `totp::tests::rfc_6238_vectors`) |
| Allow unattended access only from chosen devices | yes [[3]][s3] | yes [[13]][s13] | yes [[39]][s39] | yes (new in 2.1; approved devices, by key; tested: `approved_devices.rs the_permanent_password_from_a_new_device_asks_first`) |
| Permissions per session, changeable live | partial [[5]][s5] | yes [[11]][s11] | yes [[39]][s39] | yes (tested: `video_input.rs input_needs_control_and_permissions_change_live`) |
| Permission profiles | yes [[5]][s5] | yes [[20]][s20] | partial [[39]][s39] | partial (one default set, changeable per request; no named profiles) |
| Host sees who is connected and can end it | ? | yes [[11]][s11] | yes [[57]][s57] | yes (tested: `sign_in.rs the_host_sees_who_the_viewer_is`, `auth.rs one_time_and_permanent_password`) |
| Log of incoming connections | yes [[1]][s1] | yes [[13]][s13] | paid [[42]][s42] | yes (new in 2.1; tested: `history::tests::persists_round_trip_and_clears`, `open_entries_from_a_previous_run_are_interrupted`) |
| Works without an account | partial [[7]][s7] | yes [[32]][s32] | yes [[38]][s38] | yes (there are no accounts; tested: `with_rc_relay.rs ids_presence_offline_and_check`) |
| **Management** | | | | |
| Address book | yes [[1]][s1] | yes [[32]][s32] | partial, favorites; full with Pro [[43]][s43] | yes (tested: `devices.test.ts`, `mock::tests::password_scenarios`) |
| Groups in the address book | yes [[1]][s1] | paid [[33]][s33] | paid [[43]][s43] | yes (new in 2.1; tested: `devices.test.ts`, `types::tests::group_names_are_trimmed_and_limited`, `mock::tests::devices_move_between_groups`) |
| Search the address book | ? | ? | ? | yes (tested: `devices.test.ts`) |
| Online status of saved computers | ? | yes [[13]][s13] | ? | yes (tested: `lifecycle.rs relay_check_and_presence`) |
| Saved passwords | partial [[6]][s6] | yes [[12]][s12] | yes [[43]][s43] | yes (OS keychain; tested: `mock::tests::password_scenarios`) |
| History of outgoing connections | yes [[1]][s1] | yes [[28]][s28] | yes [[39]][s39] | yes (new in 2.1; 2.0.1 only kept the last connection per saved computer; tested: `history::tests::reconnects_and_retries_stay_one_entry`, `history.test.ts`) |
| Mass deployment | paid [[9]][s9] | yes [[34]][s34] | yes [[38]][s38] | no (skipped for now) |
| Central management console | yes [[3]][s3] | paid [[35]][s35] | paid [[42]][s42] | no (skipped, needs accounts) |
| Automatic updates | partial [[2]][s2] | yes [[36]][s36] | partial [[52]][s52] | yes (checked: the v2.0.1 release publishes the signed `latest.json` the updater reads) |
| Command line | yes [[9]][s9] | yes [[34]][s34] | yes [[38]][s38] | partial (`rc-cli` shares a screen or tests a connection, no settings; tested: `rc-cli smoke.rs`) |
| **Platforms** | | | | |
| Windows | yes [[4]][s4] | yes [[37]][s37] | yes [[38]][s38] | yes (tested: `windows_capture_sees_window`, `windows_mouse_move_lands_on_pixel`) |
| macOS | yes [[4]][s4] | yes [[37]][s37] | yes [[38]][s38] | yes (tested: `captures_main_display_when_permitted`, on CI and on a Mac) |
| Linux (X11) | yes [[4]][s4] | yes [[37]][s37] | yes [[38]][s38] | yes (tested: `linux_capture_sees_drawing` (Xvfb)) |
| Linux (Wayland) | partial [[4]][s4] | partial [[37]][s37] | partial [[44]][s44] | no (skipped) |
| Android | yes [[4]][s4] | yes [[37]][s37] | yes [[38]][s38] | no (skipped, mobile apps are out of scope) |
| iOS | partial [[4]][s4] | partial [[37]][s37] | partial [[38]][s38] | no (skipped, mobile apps are out of scope) |
| ARM (Apple silicon, Windows on ARM, Linux arm64) | yes [[4]][s4] | partial [[37]][s37] | yes [[56]][s56] | yes (checked: v2.0.1 ships universal macOS, Windows arm64 and Linux aarch64 builds) |

## Deliberately not built

* **Mobile apps (Android, iOS)**: out of scope for this desktop app.
* **Central console, custom branded client, web client**: need an account system or a hosted service, which
  RemoteControl does not have by design.
* **Mass deployment** (an installer with preset settings): packaging work per OS, for a later release.
* **Privacy screen and blocking the host's input**: need OS-specific capture exclusion and an input filter (a kernel
  or accessibility hook) on every platform, and change the capture path.
* **A Windows service** (Ctrl+Alt+Del, the sign-in screen, UAC prompts): needs an installer-managed service running
  as SYSTEM that hands sessions to the user's desktop; a larger piece of work of its own.
* **Switch sides, tabs, whiteboard, voice and video calls, remote printing, terminal, TCP tunnels, LAN discovery,
  folder transfer, files on the clipboard**: lower value for the effort; candidates for later releases.
* **Wayland**: capture needs the desktop portal and PipeWire; today a Wayland session is detected and the app explains
  how to switch to X11 (`linux_session_detection`).


## Sources

Vendor columns use only the vendors' own websites, documentation, release notes and (RustDesk) GitHub repository, read in December 2026.

1. <https://www.teamviewer.com/en/products/remote/features/>
2. <https://www.teamviewer.com/en/global/support/knowledge-base/teamviewer-remote/remote-control/remote-session-toolbar/>
3. <https://www.teamviewer.com/en/global/support/knowledge-base/teamviewer-remote/security/security-statement/>
4. <https://www.teamviewer.com/en/global/support/knowledge-base/teamviewer-remote/download-and-installation/supported-operating-systems-for-teamviewer-remote/>
5. <https://www.teamviewer.com/en/global/support/knowledge-base/teamviewer-classic/security/best-practices/restrict-access-for-connections/>
6. <https://www.teamviewer.com/en-us/global/support/knowledge-base/teamviewer-remote/remote-control/provide-unattended-remote-support/>
7. <https://www.teamviewer.com/en/global/support/knowledge-base/teamviewer-remote/remote-control/provide-attended-remote-support/>
8. <https://www.teamviewer.com/en/global/support/knowledge-base/teamviewer-classic/remote-control/in-session-features/transfer-files/>
9. <https://www.teamviewer.com/en/global/support/knowledge-base/teamviewer-remote/deployment/mass-deployment-user-guide/deploy-teamviewer-host-or-full-client-9-10/>
10. <https://support.anydesk.com/docs/connect-to-a-remote-client.md>
11. <https://support.anydesk.com/docs/accepting-the-connection.md>
12. <https://support.anydesk.com/docs/unattended-access.md>
13. <https://support.anydesk.com/docs/settings.md>
14. <https://support.anydesk.com/docs/on-premises.md>
15. <https://support.anydesk.com/docs/custom-anydesk-client.md>
16. <https://support.anydesk.com/docs/wake-on-lan.md>
17. <https://support.anydesk.com/docs/remote-restart.md>
18. <https://support.anydesk.com/docs/session-settings.md>
19. <https://support.anydesk.com/docs/keyboard-hotkeys.md>
20. <https://support.anydesk.com/docs/setting-up-permission-profiles.md>
21. <https://support.anydesk.com/docs/audio.md>
22. <https://support.anydesk.com/docs/display.md>
23. <https://support.anydesk.com/docs/screen-privacy.md>
24. <https://support.anydesk.com/docs/remote-print.md>
25. <https://support.anydesk.com/docs/whiteboard.md>
26. <https://support.anydesk.com/docs/session-recording.md>
27. <https://support.anydesk.com/docs/remote-shell.md>
28. <https://support.anydesk.com/docs/tcp-tunneling.md>
29. <https://support.anydesk.com/docs/file-manager-and-file-transfer.md>
30. <https://support.anydesk.com/docs/chat.md>
31. <https://support.anydesk.com/docs/fingerprint.md>
32. <https://support.anydesk.com/docs/creating-and-using-an-anydesk-account.md>
33. <https://support.anydesk.com/docs/address-book.md>
34. <https://support.anydesk.com/docs/command-line-interface.md>
35. <https://support.anydesk.com/docs/what-is-full-client-management.md>
36. <https://support.anydesk.com/docs/update-anydesk.md>
37. <https://support.anydesk.com/docs/supported-operating-systems.md>
38. <https://rustdesk.com/docs/en/client/>
39. <https://rustdesk.com/docs/en/self-host/client-configuration/advanced-settings/>
40. <https://rustdesk.com/blog/rustdesk-vs-vnc/>
41. <https://rustdesk.com/>
42. <https://rustdesk.com/docs/en/self-host/rustdesk-server-pro/>
43. <https://rustdesk.com/docs/en/self-host/rustdesk-server-pro/address-book/>
44. <https://rustdesk.com/docs/en/client/linux/>
45. <https://github.com/rustdesk/rustdesk/discussions/1249>
46. <https://github.com/rustdesk/rustdesk/releases/tag/1.2.6>
47. <https://github.com/rustdesk/rustdesk/releases/tag/1.4.8>
48. <https://github.com/rustdesk/rustdesk/releases/tag/1.5.0>
49. <https://github.com/rustdesk/rustdesk/releases/tag/1.2.2>
50. <https://github.com/rustdesk/rustdesk/releases/tag/1.2.0>
51. <https://github.com/rustdesk/rustdesk/releases/tag/1.3.9>
52. <https://github.com/rustdesk/rustdesk/releases/tag/1.4.0>
53. <https://github.com/rustdesk/rustdesk/releases/tag/1.4.1>
54. <https://github.com/rustdesk/rustdesk/releases/tag/1.3.0>
55. <https://github.com/rustdesk/rustdesk/releases/tag/1.2.1>
56. <https://github.com/rustdesk/rustdesk/releases/tag/1.5.4>
57. <https://github.com/rustdesk/rustdesk>

[s1]: https://www.teamviewer.com/en/products/remote/features/
[s2]: https://www.teamviewer.com/en/global/support/knowledge-base/teamviewer-remote/remote-control/remote-session-toolbar/
[s3]: https://www.teamviewer.com/en/global/support/knowledge-base/teamviewer-remote/security/security-statement/
[s4]: https://www.teamviewer.com/en/global/support/knowledge-base/teamviewer-remote/download-and-installation/supported-operating-systems-for-teamviewer-remote/
[s5]: https://www.teamviewer.com/en/global/support/knowledge-base/teamviewer-classic/security/best-practices/restrict-access-for-connections/
[s6]: https://www.teamviewer.com/en-us/global/support/knowledge-base/teamviewer-remote/remote-control/provide-unattended-remote-support/
[s7]: https://www.teamviewer.com/en/global/support/knowledge-base/teamviewer-remote/remote-control/provide-attended-remote-support/
[s8]: https://www.teamviewer.com/en/global/support/knowledge-base/teamviewer-classic/remote-control/in-session-features/transfer-files/
[s9]: https://www.teamviewer.com/en/global/support/knowledge-base/teamviewer-remote/deployment/mass-deployment-user-guide/deploy-teamviewer-host-or-full-client-9-10/
[s10]: https://support.anydesk.com/docs/connect-to-a-remote-client.md
[s11]: https://support.anydesk.com/docs/accepting-the-connection.md
[s12]: https://support.anydesk.com/docs/unattended-access.md
[s13]: https://support.anydesk.com/docs/settings.md
[s14]: https://support.anydesk.com/docs/on-premises.md
[s15]: https://support.anydesk.com/docs/custom-anydesk-client.md
[s16]: https://support.anydesk.com/docs/wake-on-lan.md
[s17]: https://support.anydesk.com/docs/remote-restart.md
[s18]: https://support.anydesk.com/docs/session-settings.md
[s19]: https://support.anydesk.com/docs/keyboard-hotkeys.md
[s20]: https://support.anydesk.com/docs/setting-up-permission-profiles.md
[s21]: https://support.anydesk.com/docs/audio.md
[s22]: https://support.anydesk.com/docs/display.md
[s23]: https://support.anydesk.com/docs/screen-privacy.md
[s24]: https://support.anydesk.com/docs/remote-print.md
[s25]: https://support.anydesk.com/docs/whiteboard.md
[s26]: https://support.anydesk.com/docs/session-recording.md
[s27]: https://support.anydesk.com/docs/remote-shell.md
[s28]: https://support.anydesk.com/docs/tcp-tunneling.md
[s29]: https://support.anydesk.com/docs/file-manager-and-file-transfer.md
[s30]: https://support.anydesk.com/docs/chat.md
[s31]: https://support.anydesk.com/docs/fingerprint.md
[s32]: https://support.anydesk.com/docs/creating-and-using-an-anydesk-account.md
[s33]: https://support.anydesk.com/docs/address-book.md
[s34]: https://support.anydesk.com/docs/command-line-interface.md
[s35]: https://support.anydesk.com/docs/what-is-full-client-management.md
[s36]: https://support.anydesk.com/docs/update-anydesk.md
[s37]: https://support.anydesk.com/docs/supported-operating-systems.md
[s38]: https://rustdesk.com/docs/en/client/
[s39]: https://rustdesk.com/docs/en/self-host/client-configuration/advanced-settings/
[s40]: https://rustdesk.com/blog/rustdesk-vs-vnc/
[s41]: https://rustdesk.com/
[s42]: https://rustdesk.com/docs/en/self-host/rustdesk-server-pro/
[s43]: https://rustdesk.com/docs/en/self-host/rustdesk-server-pro/address-book/
[s44]: https://rustdesk.com/docs/en/client/linux/
[s45]: https://github.com/rustdesk/rustdesk/discussions/1249
[s46]: https://github.com/rustdesk/rustdesk/releases/tag/1.2.6
[s47]: https://github.com/rustdesk/rustdesk/releases/tag/1.4.8
[s48]: https://github.com/rustdesk/rustdesk/releases/tag/1.5.0
[s49]: https://github.com/rustdesk/rustdesk/releases/tag/1.2.2
[s50]: https://github.com/rustdesk/rustdesk/releases/tag/1.2.0
[s51]: https://github.com/rustdesk/rustdesk/releases/tag/1.3.9
[s52]: https://github.com/rustdesk/rustdesk/releases/tag/1.4.0
[s53]: https://github.com/rustdesk/rustdesk/releases/tag/1.4.1
[s54]: https://github.com/rustdesk/rustdesk/releases/tag/1.3.0
[s55]: https://github.com/rustdesk/rustdesk/releases/tag/1.2.1
[s56]: https://github.com/rustdesk/rustdesk/releases/tag/1.5.4
[s57]: https://github.com/rustdesk/rustdesk
