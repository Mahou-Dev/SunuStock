-- Annulation Migration 7 : Approvisionnement et paiements fournisseurs

DROP TABLE IF EXISTS payment_status_history;
DROP TABLE IF EXISTS supplier_payments;
DROP TABLE IF EXISTS goods_receipts;
DROP TABLE IF EXISTS purchase_order_lines;
DROP TABLE IF EXISTS purchase_orders;
DROP FUNCTION IF EXISTS next_purchase_order_number(SMALLINT);
DROP TABLE IF EXISTS document_sequences;
