-- What people type into a page of an encrypted wiki together (wiki/sealed/live.rs) and has not been cleared away since: changes of
-- the shared text in their order, each encrypted by the browser it was made in. A row may stand for all before it.
CREATE TABLE IF NOT EXISTS encrypted_wiki_live (
    space  TEXT NOT NULL REFERENCES encrypted_wikis(space) ON DELETE CASCADE,
    page   TEXT NOT NULL,
    -- names this shared text: a copy of another one cannot be joined to it
    doc    TEXT NOT NULL,
    seq    INTEGER NOT NULL,
    data   BLOB NOT NULL,
    PRIMARY KEY (space, page, seq)
);
