CREATE TABLE purchases (id BIGINT PRIMARY KEY, buyer_id BIGINT, cents INT, state VARCHAR(12));
INSERT INTO purchases VALUES (1, 20, 320, 'NEW'), (2, 20, 260, 'PAID'), (3, 30, 110, 'NEW');
CREATE TABLE archive_orders AS SELECT * FROM purchases WHERE id = 2;
