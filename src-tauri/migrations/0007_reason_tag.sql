-- The coach's reading of reason_note when reason is 'other' (a TradeReason). NULL = no tag.
ALTER TABLE journal_entries ADD COLUMN reason_tag TEXT;
