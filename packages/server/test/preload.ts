// Test servers default to this package's directory, so they load the repository's own
// `.plasma` config and its git references. Point GitHub clones at a missing local
// path so no test reaches the network or waits on a clone at shutdown.
process.env.PLASMA_REPO_CLONE_GITHUB_BASE_URL ??= "file:///nonexistent-plasma-test-remote/"
