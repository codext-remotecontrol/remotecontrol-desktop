Pod::Spec.new do |s|
  s.name = 'RemoteEngine'
  s.version = '1.0.0'
  s.summary = 'The RemoteControl engine and its screen for React Native'
  s.license = 'MIT'
  s.author = 'Codext GmbH'
  s.homepage = 'https://codext.de/remotecontrol'
  s.source = { git: '' }
  s.platforms = { ios: '16.4' }
  s.swift_version = '5.9'
  s.static_framework = true

  s.dependency 'ExpoModulesCore'
  s.source_files = '*.swift'
  # Built by apps/mobile/scripts/build-engine.sh ios.
  s.vendored_frameworks = 'RcMobile.xcframework'
  s.frameworks = 'AVFoundation', 'CoreMedia', 'CoreVideo', 'Metal', 'QuartzCore', 'Security', 'SystemConfiguration', 'VideoToolbox'
  s.libraries = 'c++'
  s.pod_target_xcconfig = {
    'DEFINES_MODULE' => 'YES',
    'SWIFT_COMPILATION_MODE' => 'wholemodule'
  }
end
