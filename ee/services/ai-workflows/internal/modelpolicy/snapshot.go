package modelpolicy

// AdminSurface is a copy of explicit policy settings, not an authorization or
// an indicator that its configured assignment's connection is usable.
type AdminSurface struct {
	Granted  []ModelID
	Assigned ModelID
}

// AdminSnapshot copies the catalog and the requested surfaces' policy for an
// already authorized firm administrator. No connection is resolved here.
func (p *Policy) AdminSnapshot(surfaces []Surface) ([]CatalogEntry, map[Surface]AdminSurface) {
	p.mu.RLock()
	defer p.mu.RUnlock()
	catalog := make([]CatalogEntry, 0, len(p.catalog))
	for _, model := range p.catalog {
		catalog = append(catalog, model.entry)
	}
	access := make(map[Surface]AdminSurface, len(surfaces))
	for _, surface := range surfaces {
		cfg := AdminSurface{Assigned: p.assigned[slot{surface, RewriteSelection}].model}
		for id := range p.grants[surface] {
			cfg.Granted = append(cfg.Granted, id)
		}
		access[surface] = cfg
	}
	return catalog, access
}

// ApprovedModel returns the catalog entry and its runtime-local approval
// version for an admitted management operation. A revoke and re-approval
// creates a different version even when the entries have identical fields.
func (p *Policy) ApprovedModel(id ModelID) (CatalogEntry, uint64, bool) {
	p.mu.RLock()
	defer p.mu.RUnlock()
	model, ok := p.catalog[id]
	return model.entry, model.version, ok
}
