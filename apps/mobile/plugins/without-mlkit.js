const { withGradleProperties } = require('expo/config-plugins')

// expo-camera has an option for its barcode scanner, but none for its document scanner: both bring Google's ML Kit,
// which reports to Google. We scan QR codes ourselves (modules/remote-engine).
module.exports = (app) =>
  withGradleProperties(app, (c) => {
    const key = 'expo.camera.document-scanner-enabled'
    c.modResults = c.modResults.filter((p) => p.key !== key)
    c.modResults.push({ type: 'property', key, value: 'false' })
    return c
  })
