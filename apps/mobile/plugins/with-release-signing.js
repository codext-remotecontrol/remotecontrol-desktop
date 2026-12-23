const { withAppBuildGradle } = require('expo/config-plugins')

// Release builds are signed with the upload key when scripts/release-android.sh provides it, else with the debug key.
const config = `
        release {
            if (project.hasProperty('RC_STORE_FILE')) {
                storeFile file(RC_STORE_FILE)
                storePassword RC_STORE_PASSWORD
                keyAlias RC_KEY_ALIAS
                keyPassword RC_KEY_PASSWORD
            }
        }`

module.exports = (app) =>
  withAppBuildGradle(app, (c) => {
    let g = c.modResults.contents
    if (g.includes('RC_STORE_FILE')) return c
    g = g.replace(/signingConfigs \{/, (m) => m + config)
    const release = /(buildTypes \{[\s\S]*?release \{[\s\S]*?signingConfig )signingConfigs\.debug/
    if (!release.test(g)) throw new Error('with-release-signing: build.gradle changed')
    g = g.replace(release, "$1(project.hasProperty('RC_STORE_FILE') ? signingConfigs.release : signingConfigs.debug)")
    c.modResults.contents = g
    return c
  })
