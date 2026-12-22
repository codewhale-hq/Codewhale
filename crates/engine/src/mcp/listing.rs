use super::*;

impl McpPool {
    /// Get all discovered resources with server-prefixed names
    pub fn all_resources(&self) -> Vec<(String, &McpResource)> {
        Self::resources_from(&self.authorized_connections())
    }

    pub(super) fn resources_from<'a>(
        connections: &[(&'a String, &'a McpConnection)],
    ) -> Vec<(String, &'a McpResource)> {
        let mut resources = Vec::new();
        for &(server, conn) in connections {
            for resource in conn.resources() {
                // Format: mcp_{server}_{resource_name}
                // Note: resource names might contain spaces, we should probably slugify them
                let safe_name = resource.name.replace(' ', "_").to_lowercase();
                resources.push((format!("mcp_{server}_{safe_name}"), resource));
            }
        }
        resources.sort_by(|left, right| left.0.cmp(&right.0));
        resources
    }

    /// Get all discovered resource templates with server-prefixed names
    pub fn all_resource_templates(&self) -> Vec<(String, &McpResourceTemplate)> {
        Self::resource_templates_from(&self.authorized_connections())
    }

    pub(super) fn resource_templates_from<'a>(
        connections: &[(&'a String, &'a McpConnection)],
    ) -> Vec<(String, &'a McpResourceTemplate)> {
        let mut templates = Vec::new();
        for &(server, conn) in connections {
            for template in conn.resource_templates() {
                let safe_name = template.name.replace(' ', "_").to_lowercase();
                templates.push((format!("mcp_{server}_{safe_name}"), template));
            }
        }
        templates.sort_by(|left, right| left.0.cmp(&right.0));
        templates
    }

    /// Get all discovered prompts with server-prefixed names
    pub fn all_prompts(&self) -> Vec<(String, &McpPrompt)> {
        Self::prompts_from(&self.authorized_connections())
    }

    pub(super) fn prompts_from<'a>(
        connections: &[(&'a String, &'a McpConnection)],
    ) -> Vec<(String, &'a McpPrompt)> {
        let mut prompts = Vec::new();
        for &(server, conn) in connections {
            for prompt in conn.prompts() {
                // Format: mcp_{server}_{prompt}
                prompts.push((format!("mcp_{}_{}", server, prompt.name), prompt));
            }
        }
        prompts.sort_by(|left, right| left.0.cmp(&right.0));
        prompts
    }
}
