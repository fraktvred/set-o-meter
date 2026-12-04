# The frozen app's entry point (set-o-meter.spec). PyInstaller runs a script, not a package's console entry, and a
# script inside the package would lose its relative imports.
from set_o_meter import main

main()
