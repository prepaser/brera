use super::*;

impl Vm {
    pub(super) fn copy_stored_array_intersection(
        &mut self,
        source: VariableId,
        source_dimensions: &[u32],
        destination: VariableId,
        destination_dimensions: &[u32],
    ) -> bool {
        if source_dimensions.len() != destination_dimensions.len() || source_dimensions.is_empty() {
            return false;
        }
        let extents = source_dimensions
            .iter()
            .zip(destination_dimensions)
            .map(|(source, destination)| (*source).min(*destination))
            .collect::<Vec<_>>();
        if extents.contains(&0) {
            return true;
        }
        if source == destination {
            return true;
        }
        if source_dimensions == destination_dimensions
            && self.data.dense_variables[source as usize].is_none()
            && self.data.dense_variables[destination as usize].is_none()
        {
            return self.copy_sparse_array(source, destination);
        }
        let mut indices = vec![0_i64; extents.len()];
        loop {
            let value = self.get(source, &indices).clone();
            self.set_internal(destination, indices.clone(), value);

            let mut dimension = indices.len();
            loop {
                if dimension == 0 {
                    return true;
                }
                dimension -= 1;
                indices[dimension] += 1;
                if indices[dimension] < i64::from(extents[dimension]) {
                    break;
                }
                indices[dimension] = 0;
            }
        }
    }

    fn copy_sparse_array(&mut self, source: VariableId, destination: VariableId) -> bool {
        self.invalidate_array_find_cache(destination);
        let scalar = self.data.variables.get(source as usize).cloned();
        let ranges = self
            .data
            .sparse_defaults
            .iter()
            .filter(|(variable, _, _, _)| *variable == source)
            .map(|(_, prefix, dimensions, value)| {
                (
                    prefix.map_or_else(Vec::new, |prefix| vec![prefix]),
                    dimensions.to_vec(),
                    value.clone(),
                )
            })
            .collect::<Vec<_>>();
        let values = self
            .data
            .indexed_variables
            .variable(source)
            .cloned()
            .unwrap_or_default();

        let Some(scalar) = scalar else {
            return false;
        };
        self.data.variables[destination as usize] = scalar;
        self.data.sparse_defaults.remove_variable(destination);
        for (prefix, dimensions, value) in ranges {
            self.data
                .sparse_defaults
                .insert(destination, prefix, dimensions, value);
        }
        self.data
            .indexed_variables
            .replace_variable(destination, values);
        if self.data.indexed_variables.variable(destination).is_some() {
            self.data.sparse_variable_ids.insert(destination);
        } else {
            self.data.sparse_variable_ids.remove(&destination);
        }
        true
    }
}
