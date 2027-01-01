# Reborn audio fixtures

`lyrics-original.lrc` contains original demonstration text written for the local synced-lyrics
viewer. It is supplied under this repository's license and contains no copied song lyrics.

The generated fixtures are deterministic 440 Hz, ramp, artwork, metadata and
corruption inputs produced locally with FFmpeg 9.0.1 by
`tools/build/fixtures.py`. Their hashes are recorded in `manifest.json`.
`loud-24-96000-rg.flac` (2026-10-18, FFmpeg 9.0.2, `make_loud_flac`) is near full scale at 40 Hz and 8.8 kHz with
ReplayGain +6 dB and no peak tag: with a headphone profile only the limiter keeps it below full scale.

`ape-silence.ape` and `wavpack-silence.wv` are small decoder specimens because
the host FFmpeg build does not provide APE or WavPack encoders. They were
retrieved on 2026-09-18 from the Wavecor test-disc files
[`Track73.ape`](https://www.wavecor.co.uk/TestDisc/Track73.ape) and
[`Track73.wv`](https://www.wavecor.co.uk/TestDisc/Track73.wv). They remain
decoder test inputs; the generated-fixture CC0 statement does not apply to
these two files.

`covers/` (2026-12-24, Pillow 13.0.0, CC0) holds generated pictures as ordinary encoders write them: baseline,
progressive, restart-marker and CMYK JPEG, 16-bit PNG, lossy, lossless and animated WebP, and 3000×3000 PNG and WebP.

The 2026-10-04 [metadata fixtures](metadata/manifest.json) add Unicode/ID3/APE/
WAV/AIFF tags, malformed values and bounded-artwork cases. Regenerate their
metadata with `python3 tools/build/metadata_fixtures.py`; these fixture writers
are not production parsers. `tools/build/jpeg_fixture.c` uses direct host FFmpeg
libraries to generate the 4000×4000 JPEG. Generated metadata/images are CC0;
the underlying original media keeps the provenance above.

`covers/`: one-colour pictures at the size limits of `bound_artwork` (media.c), made with Pillow
(`Image.new("L", (5000, 5000), 90).save(…, quality=40, progressive=True, optimize=True)`, likewise
`scan-6000.jpg` and `progressive-6000.jpg`; `whole-4000.png` from mode `P`). CC0.
