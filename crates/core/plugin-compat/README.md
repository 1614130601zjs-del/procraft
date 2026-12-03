# Plugin compatibility suite

Version 2 plugins built against each plugin interface the app has shipped, kept as they were built:
`api1/` holds plugins built against `procraft@1`. The core's tests load every file here on every
change (`cargo test -p procraft-core compatibility`), and the example plugin's test runs it end to
end, so a change that would break a plugin already out there fails CI.

These files are frozen. Never pack over one, even when its source changes: pack the new one under a
new name (`python tools/pack_plugin_v2.py <folder> --compat <name>`), which also writes its line in
`sources.txt` (its name, the file's SHA-256, the digest of the folder and SDK it was built from, and
the folder).
