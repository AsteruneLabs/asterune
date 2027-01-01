# The engine's own packages

`@asterune/*`, bundled with the engine (`asterune package add @asterune/character`
adds one to a game without the network). Each folder is a package
(`package.json`, and the usual `scenes/`, `Server/`, `Client/`, `Shared/`,
`features/`, `rust/`). Their native code ships inside the engine: a core
script names its package (`CoreScript::package`) and runs only in a game that
uses it.
