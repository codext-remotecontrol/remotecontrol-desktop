const path = require('node:path')
const { getDefaultConfig } = require('expo/metro-config')

const config = getDefaultConfig(__dirname)

if (process.env.EXPO_PUBLIC_MOCK_ENGINE === '1') {
  if (process.env.NODE_ENV === 'production') throw new Error('The mock engine must not be part of a release bundle.')
  const mock = path.join(__dirname, 'mock/remote-engine/index.ts')
  const resolve = config.resolver.resolveRequest
  config.resolver.resolveRequest = (context, name, platform) =>
    name === '@/engine'
      ? { type: 'sourceFile', filePath: mock }
      : (resolve ?? context.resolveRequest)(context, name, platform)
}

module.exports = config
