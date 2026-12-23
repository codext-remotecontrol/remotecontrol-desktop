const { AndroidConfig, withAndroidManifest } = require('expo/config-plugins')

// Expo's list lacks this one. A Bluetooth keyboard with arrow keys changes it, and Android would restart the activity
// in the middle of a session.
module.exports = (app) =>
  withAndroidManifest(app, (c) => {
    const activity = AndroidConfig.Manifest.getMainActivityOrThrow(c.modResults)
    const changes = activity.$['android:configChanges'].split('|')
    if (!changes.includes('navigation')) activity.$['android:configChanges'] = [...changes, 'navigation'].join('|')
    return c
  })
