# Phone apps (iOS, iPadOS, Android)

`apps/mobile` is one Expo app for iPhone, iPad and Android. It views and controls computers that run RemoteControl;
it never shares the phone's own screen.

```
apps/mobile/src                         screens and controls (React Native, expo-router)
apps/mobile/modules/remote-engine       Expo module: types.ts, src/engine.ts and src/RemoteScreen.tsx are the contract
  ios/       Swift: decode (VideoToolbox), draw, touch, keyboards, sound
  android/   Kotlin: decode (MediaCodec), draw, touch, keyboards, sound
crates/rc-mobile                        rc-engine's viewer for phones: C API (include/rc_mobile.h) and JNI
crates/rc-engine                        the same viewer engine as on the desktop
```

## What never touches JavaScript

Video, pointer, touch, scrolling, typing and sound go straight between the engine and the native view. React draws the
controls around the picture and gets session events (status, host, stats, files, chat). So a busy JavaScript thread
never delays the picture or a click.

* **Video**: the engine hands over H.264 (Annex B) access units on its own threads; the view decodes in hardware and
  shows each picture as soon as it is ready, without a playout buffer. After a decode error, a lost surface or a return
  from the background the view asks for a key frame (`{"t":"keyframe"}`).
* **Pointer**: drawn by the view at once, before the computer answers. The computer's `cursor` events correct it only
  while the person is not moving it.
* **Sound**: the engine decodes Opus to 48 kHz stereo; the view plays it with about 60 ms of buffer.

## Touch

| | Touch mode | Trackpad mode |
|---|---|---|
| Tap | click there | click at the pointer |
| Two-finger tap | right click there | right click at the pointer |
| Long press | right click there; keep holding and move: drag | - |
| Double tap, hold and move | - | drag |
| One finger moves | moves the picture while zoomed in, else drags the pointer | moves the pointer |
| Two fingers move | scroll, with momentum | scroll, with momentum |
| Pinch | zoom, 1x to 8x | zoom; the picture follows the pointer |
| Three-finger tap | show or hide the controls | same |

A mouse, a trackpad, an Apple Pencil and a hardware keyboard work as on a computer: hover moves the pointer, all
buttons and wheels are passed on, keys go as positions (`KeyboardEvent.code`).

## Connect links

`https://codext.de/remotecontrol/connect#id=123456789&pw=ab12cd` and `remotecontrol://connect?id=...&pw=...`. The first is
what the computer shows as a QR code: the part after `#` never reaches a server. Scanned inside the app it connects at
once; opened from outside it fills in the connect sheet and waits for a tap.

`&relay=wss%3A%2F%2F...` names the computer's own relay; without it the link means the Codext Relay. If a link would move a
computer the phone already knows to another relay, the app asks first.

## Build

```
cd apps/mobile
bun install
scripts/build-engine.sh ios        # or android; needs Rust, Xcode or the Android NDK
bunx expo prebuild -p ios && bunx expo run:ios
```

`rc-cli host --synthetic --password test1234` is a host with a moving test pattern (real H.264, no input injected).

The patches in `apps/mobile/patches` have to be made again when the package gets a new version:

- `@expo/ui`: menus and dialogs on Android take the blue of the app (`src/ui/NativeTheme.android.tsx`) instead of the
  pink Material picks by itself.
- `expo-sqlite`: iOS no longer asks for an extension the app doesn't use, which took half a second of every start.
- `expo-symbols`: icons on Android ignore the text size of the system. Their box doesn't grow, so they were cut off.
- `react-native-screens`: a sheet on Android whose content grew right before it slid in went back below the edge of the
  screen, in about 1 of 150 openings.

## Android traps

- While the screen turns or folds, the system reports the keyboard as gone or takes the focus from the window for a
  moment. `SoftKeyboard.kt` looks again before it believes that somebody closed it.
- Google's keyboard turns dictation off for a field with `IME_FLAG_NO_PERSONALIZED_LEARNING`. Without the flag it still
  learned no English word typed in a session, because of `TYPE_TEXT_FLAG_NO_SUGGESTIONS` (tried with an invented one).
- `KeyboardAvoidingView` measures a sheet while it still slides in. `src/ui/AboveKeyboard.android.tsx` does without.
- The sound buffer starts at 20 ms and grows when the output drops out: some outputs, such as Bluetooth, fetch more than
  that at once.
