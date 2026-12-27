PRAGMA secure_delete=ON;
PRAGMA wal_autocheckpoint=0;
PRAGMA synchronous=FULL;
CREATE TABLE IF NOT EXISTS origin(singleton INTEGER PRIMARY KEY CHECK(singleton=1),identity BLOB NOT NULL);
CREATE TABLE IF NOT EXISTS history(position INTEGER PRIMARY KEY,record BLOB NOT NULL);
CREATE TABLE IF NOT EXISTS statements(kind TEXT,issuer BLOB,id BLOB,statement BLOB NOT NULL,
PRIMARY KEY(kind,issuer,id));
CREATE TABLE IF NOT EXISTS consumed(nonce BLOB PRIMARY KEY,space BLOB,principal BLOB,verb INTEGER,
expires INTEGER,consumed INTEGER,evidence BLOB,surface INTEGER);
CREATE TABLE IF NOT EXISTS retries(ingress INTEGER PRIMARY KEY,principal BLOB NOT NULL,
target BLOB NOT NULL,retry_key BLOB NOT NULL,batch INTEGER NOT NULL,outcome BLOB NOT NULL,
UNIQUE(principal,target,retry_key));
CREATE TABLE IF NOT EXISTS lookup_keys(principal BLOB,target BLOB,event BLOB,ingress INTEGER,
PRIMARY KEY(principal,target,event));
CREATE TABLE IF NOT EXISTS bounds(bound INTEGER PRIMARY KEY);
CREATE TABLE IF NOT EXISTS gaps(generation INTEGER PRIMARY KEY);
CREATE TABLE IF NOT EXISTS dispatch(id BLOB NOT NULL,attempt INTEGER NOT NULL,
terminal INTEGER NOT NULL,record BLOB NOT NULL,PRIMARY KEY(id,attempt,terminal));
CREATE INDEX IF NOT EXISTS unanswered ON dispatch(id,attempt) WHERE terminal=0;
CREATE TABLE IF NOT EXISTS plane(kind TEXT NOT NULL,id INTEGER NOT NULL,record BLOB NOT NULL,
PRIMARY KEY(kind,id));
