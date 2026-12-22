-- Policies get a PDF (ADR-136): a record kind for reports, so a policy can
-- be sent for signature as a document.

ALTER TABLE reports DROP CONSTRAINT reports_record_check;
ALTER TABLE reports ADD CONSTRAINT reports_record_check
    CHECK (record IN ('invoice', 'quote', 'purchase_order', 'business_review', 'ticket', 'agreement', 'policy'));
ALTER TABLE report_defaults DROP CONSTRAINT report_defaults_record_check;
ALTER TABLE report_defaults ADD CONSTRAINT report_defaults_record_check
    CHECK (record IN ('invoice', 'quote', 'purchase_order', 'business_review', 'ticket', 'agreement', 'policy'));
