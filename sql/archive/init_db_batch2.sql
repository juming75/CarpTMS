-- Batch 2: Business tables
CREATE TABLE IF NOT EXISTS organizations (
    org_id SERIAL PRIMARY KEY,
    org_name VARCHAR(200) NOT NULL,
    parent_org_id INTEGER REFERENCES organizations(org_id),
    org_type VARCHAR(50) NOT NULL DEFAULT 'company',
    contact_person VARCHAR(100),
    contact_phone VARCHAR(20),
    address TEXT,
    created_at TIMESTAMP NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMP
);

CREATE TABLE IF NOT EXISTS departments (
    department_id SERIAL PRIMARY KEY,
    department_name VARCHAR(200) NOT NULL,
    parent_department_id INTEGER REFERENCES departments(department_id),
    manager_id INTEGER,
    manager_name VARCHAR(100),
    phone VARCHAR(20),
    description TEXT,
    create_time TIMESTAMP NOT NULL DEFAULT NOW(),
    update_time TIMESTAMP
);

CREATE TABLE IF NOT EXISTS orders (
    order_id SERIAL PRIMARY KEY,
    order_no VARCHAR(100) UNIQUE NOT NULL,
    customer_name VARCHAR(200),
    origin_address TEXT,
    destination_address TEXT,
    cargo_weight DOUBLE PRECISION,
    cargo_type VARCHAR(100),
    order_status VARCHAR(30) NOT NULL DEFAULT 'pending',
    vehicle_id INTEGER,
    driver_id INTEGER,
    total_amount DECIMAL(12,2),
    created_by INTEGER,
    created_at TIMESTAMP NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMP
);

CREATE TABLE IF NOT EXISTS order_items (
    item_id SERIAL PRIMARY KEY,
    order_id INTEGER REFERENCES orders(order_id),
    item_name VARCHAR(200) NOT NULL,
    quantity DOUBLE PRECISION NOT NULL DEFAULT 1,
    unit_price DECIMAL(12,2),
    subtotal DECIMAL(12,2)
);

CREATE TABLE IF NOT EXISTS finance_costs (
    cost_id SERIAL PRIMARY KEY,
    cost_type VARCHAR(50) NOT NULL,
    amount DECIMAL(12,2) NOT NULL,
    description TEXT,
    related_order_id INTEGER,
    vehicle_id INTEGER,
    expense_date DATE NOT NULL DEFAULT CURRENT_DATE,
    created_by INTEGER,
    created_at TIMESTAMP NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS finance_invoices (
    invoice_id SERIAL PRIMARY KEY,
    invoice_no VARCHAR(100) UNIQUE NOT NULL,
    invoice_type VARCHAR(30) NOT NULL DEFAULT 'income',
    amount DECIMAL(12,2) NOT NULL,
    status VARCHAR(20) NOT NULL DEFAULT 'pending',
    customer_name VARCHAR(200),
    related_order_id INTEGER,
    issue_date DATE,
    due_date DATE,
    created_at TIMESTAMP NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS logistics_tracks (
    track_id SERIAL PRIMARY KEY,
    order_id INTEGER,
    vehicle_id INTEGER,
    latitude DOUBLE PRECISION,
    longitude DOUBLE PRECISION,
    speed DOUBLE PRECISION,
    direction DOUBLE PRECISION,
    location_time TIMESTAMP NOT NULL DEFAULT NOW(),
    address TEXT,
    created_at TIMESTAMP NOT NULL DEFAULT NOW()
);
