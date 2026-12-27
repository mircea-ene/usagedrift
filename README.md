# usagedrift

A command-line tool that will help you find out why your coding agent usage changed.

> In development. Nothing is usable yet.

## The problem

People who use Claude Code every day sometimes see their usage jump. The cause could be a new version, a plugin, the model, the effort level or simply different work. Usage totals show that something changed, but not what changed with it.

## The idea

usagedrift will read the session logs on your own machine, find the day a usage metric changed, and list what else changed on that day. It should also say so when there is not enough data for an answer, or when your own token use did not change and the cause is therefore somewhere else.

## License

[MIT](LICENSE)
