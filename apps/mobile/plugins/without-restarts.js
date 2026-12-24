const { AndroidConfig, withAndroidManifest } = require('expo/config-plugins')

// Expo's list lacks these, and Android would restart the activity in the middle of a session: a Bluetooth keyboard with
// arrow keys changes `navigation`, a foldable or an external display can change `density`, the person `fontScale`.
const WITHOUT_RESTART = ['navigation', 'density', 'fontScale']

module.exports = (app) =>
  withAndroidManifest(app, (c) => {
    const activity = AndroidConfig.Manifest.getMainActivityOrThrow(c.modResults)
    const changes = activity.$['android:configChanges'].split('|')
    activity.$['android:configChanges'] = [...new Set([...changes, ...WITHOUT_RESTART])].join('|')
    return c
  })
