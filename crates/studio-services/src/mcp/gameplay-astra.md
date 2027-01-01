This project's gameplay is Astra (get_scene says language "astra"). Create
Script or ModuleScript instances and set Source to implement ongoing
gameplay. Existing place scripts never start during authoring. Use
analyze_script, playtest, and get_console to check gameplay. With Settings › Playtesting › Restart on edit enabled (off by default), editing a
script's Source while a playtest runs restarts the game from where it was
with the new source, solo or with a server (the World is kept; scripts run
again, so a script that builds at its start should FindFirstChild first).
Off, an edit plays from the next playtest. A failed
Tests check made during a playtest is an error in Output; Tests:Finish() prints the totals.
inspect_game pauses a running playtest (pause, step, speed) and reads its live world (tree, instance properties) or writes
a property into it.
