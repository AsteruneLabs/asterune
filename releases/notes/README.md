# Release notes

Each stable or beta release requires a Markdown file named for its version, such as `26.1.0.md` or `26.2.0-beta.1.md`. Add the file on the release branch before pushing the tag. The workflow rejects tags without notes during `asterune-release check-tag`. For nightly builds, the workflow generates notes from the commit list.

The same text appears in the GitHub release body, the channel manifest’s `notes` field, the website release page, and Studio’s **What's new** view. Studio shows it once after an update.

Describe changes visible to Studio users first, then list fixes and any required actions, such as upgrading a project or updating API calls. See [Releasing Asterune](../../docs/technical/releasing.md) for the release procedure.
