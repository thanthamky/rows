CREATE EXTENSION IF NOT EXISTS postgis;

CREATE TABLE IF NOT EXISTS public.cities (
    id SERIAL PRIMARY KEY,
    name VARCHAR(120) NOT NULL,
    country VARCHAR(80) NOT NULL,
    population BIGINT NOT NULL,
    category VARCHAR(40) DEFAULT 'capital',
    geom geometry(Point, 4326) NOT NULL
);

CREATE INDEX IF NOT EXISTS cities_geom_idx ON public.cities USING GIST (geom);

INSERT INTO public.cities (name, country, population, category, geom) VALUES
    ('Bangkok', 'Thailand', 10722815, 'capital', ST_SetSRID(ST_MakePoint(100.5018, 13.7563), 4326)),
    ('Chiang Mai', 'Thailand', 127240, 'city', ST_SetSRID(ST_MakePoint(98.9853, 18.7883), 4326)),
    ('Phuket', 'Thailand', 416582, 'city', ST_SetSRID(ST_MakePoint(98.3923, 7.8804), 4326)),
    ('Singapore', 'Singapore', 5685807, 'capital', ST_SetSRID(ST_MakePoint(103.8198, 1.3521), 4326)),
    ('Tokyo', 'Japan', 13960000, 'capital', ST_SetSRID(ST_MakePoint(139.6917, 35.6895), 4326)),
    ('London', 'United Kingdom', 8982000, 'capital', ST_SetSRID(ST_MakePoint(-0.1276, 51.5072), 4326)),
    ('Paris', 'France', 2161000, 'capital', ST_SetSRID(ST_MakePoint(2.3522, 48.8566), 4326)),
    ('New York', 'USA', 8336817, 'city', ST_SetSRID(ST_MakePoint(-74.0060, 40.7128), 4326)),
    ('Sydney', 'Australia', 5312163, 'city', ST_SetSRID(ST_MakePoint(151.2093, -33.8688), 4326)),
    ('Alexandria', 'Egypt', 5200000, 'city', ST_SetSRID(ST_MakePoint(29.9187, 31.2001), 4326))
ON CONFLICT DO NOTHING;

CREATE TABLE IF NOT EXISTS public.parcels (
    id SERIAL PRIMARY KEY,
    code VARCHAR(40) NOT NULL,
    zone VARCHAR(40) NOT NULL,
    area_sqm DOUBLE PRECISION NOT NULL,
    geom geometry(Polygon, 4326) NOT NULL
);

CREATE INDEX IF NOT EXISTS parcels_geom_idx ON public.parcels USING GIST (geom);

INSERT INTO public.parcels (code, zone, area_sqm, geom) VALUES
    ('BKK-001', 'commercial', 24500.0, ST_GeomFromText('POLYGON((100.49 13.74, 100.51 13.74, 100.51 13.76, 100.49 13.76, 100.49 13.74))', 4326)),
    ('BKK-002', 'residential', 18200.0, ST_GeomFromText('POLYGON((100.51 13.74, 100.53 13.74, 100.53 13.76, 100.51 13.76, 100.51 13.74))', 4326)),
    ('BKK-003', 'park', 42000.0, ST_GeomFromText('POLYGON((100.50 13.76, 100.52 13.76, 100.52 13.78, 100.50 13.78, 100.50 13.76))', 4326))
ON CONFLICT DO NOTHING;

CREATE TABLE IF NOT EXISTS public.roads (
    id SERIAL PRIMARY KEY,
    name VARCHAR(120) NOT NULL,
    road_class VARCHAR(40) NOT NULL,
    geom geometry(LineString, 4326) NOT NULL
);

CREATE INDEX IF NOT EXISTS roads_geom_idx ON public.roads USING GIST (geom);

INSERT INTO public.roads (name, road_class, geom) VALUES
    ('Sukhumvit Road', 'primary', ST_GeomFromText('LINESTRING(100.48 13.74, 100.53 13.73, 100.58 13.72)', 4326)),
    ('Rama IV Road', 'primary', ST_GeomFromText('LINESTRING(100.50 13.73, 100.53 13.735, 100.56 13.74)', 4326)),
    ('Phahon Yothin', 'highway', ST_GeomFromText('LINESTRING(100.54 13.76, 100.55 13.80, 100.57 13.85)', 4326))
ON CONFLICT DO NOTHING;
