-- The public push webhook (`POST /api/push/webhook`, sse.rs) looks a subscription up by its token: without these
-- indexes each unauthenticated call scanned both tables.
CREATE INDEX IF NOT EXISTS push_subscriptions_webhook_token ON push_subscriptions(webhook_token);
CREATE INDEX IF NOT EXISTS contact_push_subscriptions_webhook_token ON contact_push_subscriptions(webhook_token);
