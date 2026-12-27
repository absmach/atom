-- A publisher takes a batch of events for a limited time, so that it can wait
-- for the broker without an open transaction. `claim_id` says who has an event:
-- only that claim records a result. `available_at` is when the event may be
-- taken next: the end of the claim, or of the pause after a refused attempt.

ALTER TABLE event_outbox ADD COLUMN claim_id UUID NULL;
ALTER TABLE event_outbox ADD COLUMN available_at TIMESTAMPTZ NULL;
