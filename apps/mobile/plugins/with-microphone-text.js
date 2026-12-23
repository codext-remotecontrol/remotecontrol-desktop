const { withInfoPlist } = require('expo/config-plugins')

// The camera library mentions the microphone, so Apple wants a text, although the app never asks for it. First in the
// list of plugins, so that it runs after those that take the text out.
module.exports = (config) =>
  withInfoPlist(config, (c) => {
    c.modResults.NSMicrophoneUsageDescription = 'RemoteControl uses the camera to scan codes and does not record sound.'
    return c
  })
