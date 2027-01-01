# Search in a private mailbox: a test

Could Caley keep a mail account's mail encrypted for its user (only their vault opens it) and still search it well? Then
the search has to run on the user's device. This test is not part of Caley, and nothing in Caley uses it.

It makes 50,000 invented mails (10 years, German and English, 2,757 characters each on average), encrypts their texts as
the server would (ECDH P-256 and ML-KEM-768, AES-256-GCM, compressed), and has a browser open them, build an encrypted
index (SQLite's FTS5, ChaCha20, in the browser's private files) and search it. What each search must find is counted
without an index first.

## Results

Chromium 2027-01, a cloud server's core at 2.3 GHz. Times without the download.

| | Words and their forms | Any part of a word |
|---|---|---|
| Download | 57 MB | 57 MB |
| Building the index, once | 37 s | 79 s |
| The newest 5,000 mails can be searched after | 2.8 s | 4.3 s |
| Index on the device | 130 MB | 589 MB |
| Memory while building (SQLite's) | 44 MB | 44 MB |
| Opening the index after an unlock | 15 ms | 18 ms |
| The newest 50 hits, each search's usual time | under 2 ms | under 5 ms |
| A mail added | 1.2 ms | 1.3 ms |

- All searches with a known answer found exactly the right number of mails.
- No readable text was in the index's files (the same check does find it in an index without encryption).
- Parts of words also work with the small index: its words are read once (1 s, 319,000 of them), those with the part are
  looked up (about 10 ms) and searched for. For very short parts only the 200 most used words are searched, so some mails
  are missed ("ung": 32,406 of 37,953), and since the index holds stems, a few more mails than the exact part match.
- With a quarter of one core, as a stand-in for a weak phone: 12,500 mails in 48 s, so 50,000 in over 3 minutes (reckoned,
  not run); searches mostly under 35 ms, opening 0.3 s.
- Opening mails encrypted one by one costs 0.8 ms each (40 s for 50,000); 250 together make that 1.6 s in all.
- A browser lets only one tab have the index's files open: a second tab is refused, so the tabs would have to share one.

Not tested: a real phone, Safari and Firefox (whether they keep 130 MB for good, too), SQLite in the Android app, and real
mail, which has longer and stranger texts than invented ones.

## Running it

    npm install
    node generate.mjs 50000     # the mailbox, into site/data/
    node build.mjs
    node serve.mjs              # http://localhost:8090/
    node bench.mjs              # the same in a Chromium without a window (CHROMIUM: its path)

On an Android phone at the computer: `adb reverse tcp:8090 tcp:8090`, then open http://localhost:8090/ there. Anywhere else
the page needs https.
