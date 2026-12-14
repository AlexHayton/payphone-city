## How it was made

Payphone City started with two wishes: to learn how the 1997 game really
worked, from its cities built out of blocks to its traffic, police and
missions, and to play it on macOS.

It is written from scratch in Rust: readers for the original file formats
(maps, styles, fonts and sounds), a renderer, the city's traffic and people,
and an interpreter for the mission scripts. Nothing from the original program
was disassembled. Where its behaviour was unknown, the original was run in
DOSBox and measured from screenshots. Two open-source projects that studied
the same files, Carnage3D and AmiGTA1, filled in much of the rest; the
notices below credit them.

The same code runs on macOS, Windows, Linux, in a web browser and on Android.
It plays your own copy of the original data. It also comes with Windy City
'93, an original campaign with its own city, missions, art and radio music,
so there is something to play without it.
