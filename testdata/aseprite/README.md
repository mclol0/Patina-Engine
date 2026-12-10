# Native Aseprite decoder fixtures

The sprites and reference PNGs in this directory are from the MIT-licensed ah-asefile test corpus at revision `43b15fa3f535f012c9316c879b54e522f768a7d2`. The accompanying LICENSE contains the upstream copyright and permission notice. The parser tests examine the authored metadata and source pixels. The composition tests compare images against the corresponding reference PNG where available. [Upstream test assets](https://github.com/Asset-Hoard/ah-asefile/tree/43b15fa3f535f012c9316c879b54e522f768a7d2/tests/data)

`tilemap_external.aseprite` derives from the same MIT `tilemap.aseprite`. It keeps the original cell layer and tile metadata and references the original file for both tilesets’ pixels. The external and embedded versions should match `tilemap.png`.
