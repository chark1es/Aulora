# The pictures of the test

Each `.rgb` has 256 by 144 pixels of three bytes, and the `.mask` beside it is what MediaPipe 1.5.0 found
in it. [`record.py`](../../data/record.py) wrote them. No picture of a living person is among them.

| Picture | What it is | Source | Status |
| --- | --- | --- | --- |
| `figure` | A head and shoulders, drawn by the script | Ours | That of this repository |
| `gogh` | Vincent van Gogh, *Self-Portrait*, 1887 | [Wikimedia Commons, from Google Arts & Culture](https://commons.wikimedia.org/wiki/File:Vincent_van_Gogh_-_Self-Portrait_-_Google_Art_Project_(454045).jpg) | Public domain |
| `holbein` | Hans Holbein the Younger, *The Ambassadors*, 1533 | [Wikimedia Commons, from Google Arts & Culture](https://commons.wikimedia.org/wiki/File:Hans_Holbein_the_Younger_-_The_Ambassadors_-_Google_Art_Project.jpg) | Public domain |
| `leonardo` | Leonardo da Vinci, *Mona Lisa*, 1503 to 1506 | [Wikimedia Commons, from C2RMF, retouched](https://commons.wikimedia.org/wiki/File:Mona_Lisa,_by_Leonardo_da_Vinci,_from_C2RMF_retouched.jpg) | Public domain |

The status is the one that Wikimedia Commons gives, for the painting and for its photograph. The pictures are
only in the tests, and no program that we ship has them.
