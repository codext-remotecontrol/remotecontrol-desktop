import type { ExpoConfig } from 'expo/config'

const blue = '#1273F0'

const config: ExpoConfig = {
  name: 'RemoteControl',
  slug: 'remotecontrol',
  owner: 'codext-gmbh',
  version: '1.0.1',
  scheme: 'remotecontrol',
  orientation: 'default',
  userInterfaceStyle: 'automatic',
  icon: './assets/icon.png',
  ios: {
    bundleIdentifier: 'de.codext.remotecontrol',
    buildNumber: '3',
    supportsTablet: true,
    requireFullScreen: false,
    associatedDomains: ['applinks:codext.de'],
    infoPlist: {
      CADisableMinimumFrameDurationOnPhone: true,
      ITSAppUsesNonExemptEncryption: false,
      LSSupportsOpeningDocumentsInPlace: true,
      UIFileSharingEnabled: true,
      UIApplicationSupportsIndirectInputEvents: true,
      NSLocalNetworkUsageDescription:
        'RemoteControl connects straight to your computer when both are on the same network. That makes the picture faster.',
      NSFaceIDUsageDescription: 'Unlock RemoteControl with Face ID.',
      NSPhotoLibraryAddUsageDescription: 'Save screenshots of your computer to Photos.',
    },
  },
  android: {
    package: 'de.codext.remotecontrol',
    versionCode: 5,
    allowBackup: false,
    adaptiveIcon: {
      foregroundImage: './assets/icon-foreground.png',
      monochromeImage: './assets/icon-monochrome.png',
      backgroundColor: blue,
    },
    predictiveBackGestureEnabled: false,
    intentFilters: [
      {
        action: 'VIEW',
        autoVerify: true,
        data: [{ scheme: 'https', host: 'codext.de', path: '/remotecontrol/connect' }],
        category: ['BROWSABLE', 'DEFAULT'],
      },
    ],
    blockedPermissions: [
      'android.permission.RECORD_AUDIO',
      'android.permission.READ_EXTERNAL_STORAGE',
      'android.permission.WRITE_EXTERNAL_STORAGE',
      'android.permission.SYSTEM_ALERT_WINDOW',
    ],
  },
  plugins: [
    './plugins/with-microphone-text',
    'expo-router',
    [
      'expo-build-properties',
      {
        android: {
          minSdkVersion: 26,
          enableMinifyInReleaseBuilds: true,
          enableShrinkResourcesInReleaseBuilds: true,
          // The engine is built for these; without it the app must not be offered.
          buildArchs: ['arm64-v8a', 'armeabi-v7a', 'x86_64'],
        },
      },
    ],
    [
      'expo-camera',
      {
        cameraPermission: 'Scan the code on your computer to connect to it.',
        recordAudioAndroid: false,
        microphonePermission: false,
        barcodeScannerEnabled: false,
      },
    ],
    [
      'expo-image-picker',
      {
        photosPermission: 'Pick photos to send to your computer.',
        cameraPermission: 'Scan the code on your computer to connect to it.',
        microphonePermission: false,
      },
    ],
    ['expo-local-authentication', { faceIDPermission: 'Unlock RemoteControl with Face ID.' }],
    ['expo-secure-store', { configureAndroidBackup: false, faceIDPermission: false }],
    ['expo-localization', { supportedLocales: ['en', 'de'] }],
    ['expo-splash-screen', { image: './assets/splash.png', imageWidth: 120, backgroundColor: '#F3F3F5', dark: { image: './assets/splash.png', backgroundColor: '#1B1B1D' } }],
    'expo-font',
    'expo-image',
    'expo-sharing',
    'expo-status-bar',
    'expo-web-browser',
    './plugins/with-release-signing',
    './plugins/without-mlkit',
    './plugins/with-keyboard-changes',
  ],
  locales: {
    de: {
      ios: {
        NSCameraUsageDescription: 'Scannen Sie den Code auf Ihrem Computer, um sich mit ihm zu verbinden.',
        NSFaceIDUsageDescription: 'Entsperren Sie RemoteControl mit Face ID.',
        NSLocalNetworkUsageDescription:
          'RemoteControl verbindet sich direkt mit Ihrem Computer, wenn beide im selben Netzwerk sind. So kommt das Bild schneller an.',
        NSMicrophoneUsageDescription: 'RemoteControl nutzt die Kamera zum Scannen von Codes und nimmt keinen Ton auf.',
        NSPhotoLibraryAddUsageDescription: 'Sichern Sie Bildschirmfotos Ihres Computers in Fotos.',
        NSPhotoLibraryUsageDescription: 'Wählen Sie Fotos aus, die Sie an Ihren Computer senden möchten.',
      },
    },
  },
  experiments: { typedRoutes: true, reactCompiler: true },
}

export default config
