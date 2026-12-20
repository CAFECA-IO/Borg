-- Info: (20261220 - Luphia) A rebuildable local projection. Integer wei amounts remain decimal text.
PRAGMA foreign_keys = ON;
PRAGMA journal_mode = WAL;
PRAGMA synchronous = NORMAL;
CREATE TABLE IF NOT EXISTS blocks(
    height INTEGER PRIMARY KEY, hash TEXT UNIQUE NOT NULL, time INTEGER NOT NULL,
    complete INTEGER NOT NULL, n INTEGER
);
CREATE INDEX IF NOT EXISTS gap ON blocks(height) WHERE complete=0;
CREATE INDEX IF NOT EXISTS chain_time ON blocks(time);
CREATE TABLE IF NOT EXISTS txs(
    height INTEGER NOT NULL REFERENCES blocks(height) ON DELETE CASCADE,
    pos INTEGER NOT NULL, hash TEXT UNIQUE NOT NULL, sender TEXT NOT NULL, recipient TEXT,
    method TEXT NOT NULL, amount TEXT NOT NULL, fee TEXT NOT NULL, success INTEGER NOT NULL,
    gas INTEGER NOT NULL, nonce TEXT NOT NULL, PRIMARY KEY(height,pos)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS by_sender ON txs(sender,height DESC,pos);
CREATE INDEX IF NOT EXISTS by_recipient ON txs(recipient,height DESC,pos);
CREATE INDEX IF NOT EXISTS by_method ON txs(method,height DESC,pos);
CREATE INDEX IF NOT EXISTS by_result ON txs(success,height DESC,pos);
CREATE INDEX IF NOT EXISTS by_height ON txs(height DESC,pos);
CREATE TABLE IF NOT EXISTS events(
    height INTEGER NOT NULL, pos INTEGER NOT NULL, ordinal INTEGER NOT NULL,
    kind TEXT NOT NULL, ref TEXT NOT NULL, data TEXT NOT NULL,
    PRIMARY KEY(height,pos,ordinal),
    FOREIGN KEY(height,pos) REFERENCES txs(height,pos) ON DELETE CASCADE
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS event_ref ON events(kind,ref,height);
CREATE INDEX IF NOT EXISTS event_kind ON events(kind,height);
