const { withAndroidManifest, withGradleProperties } = require('expo/config-plugins')

const HINT = 'com.google.mlkit.vision.DEPENDENCIES'

// expo-camera has an option for its barcode scanner, but none for its document scanner: both bring Google's ML Kit,
// which reports to Google. We scan QR codes ourselves (modules/remote-engine). Its manifest also asks Play Services to
// download the barcode module.
module.exports = (app) =>
  withAndroidManifest(
    withGradleProperties(app, (c) => {
      const key = 'expo.camera.document-scanner-enabled'
      c.modResults = c.modResults.filter((p) => p.key !== key)
      c.modResults.push({ type: 'property', key, value: 'false' })
      return c
    }),
    (c) => {
      const main = c.modResults.manifest.application[0]
      c.modResults.manifest.$['xmlns:tools'] = 'http://schemas.android.com/tools'
      main['meta-data'] = (main['meta-data'] ?? []).filter((m) => m.$['android:name'] !== HINT)
      main['meta-data'].push({ $: { 'android:name': HINT, 'tools:node': 'remove' } })
      return c
    },
  )
