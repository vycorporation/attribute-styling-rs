-- Audit model: ChatGPT (GPT-6.3 Astra, Max)
-- Audit date: 2026-12-25
-- Build the synthetic ITEMS table and indexes used by the read-only adapter tests.

CREATE TABLE ITEMS (
    ID INTEGER PRIMARY KEY,
    CLASS INTEGER,
    CATEGORY TEXT,
    NAME TEXT,
    TAGS TEXT,
    CONTENT TEXT,
    KEY TEXT UNIQUE
);
CREATE INDEX ITEMS_ID ON ITEMS (ID);
CREATE INDEX ITEMS_CLASS ON ITEMS (CLASS);
CREATE INDEX ITEMS_KEY ON ITEMS (KEY);
