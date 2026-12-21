output "dns" {
  description = "Point host and portal_host here: CNAMEs to App Platform's default domain (it then issues certificates), or A records to the Droplet."
  value = var.shape == "app_platform" ? {
    names  = [var.host, var.portal_host]
    target = digitalocean_app.main[0].default_ingress
    } : {
    names  = [var.host, var.portal_host]
    target = digitalocean_droplet.compose[0].ipv4_address
  }
}

locals {
  bootstrap_args = "admin bootstrap --org-name 'Your Company' --email you@example.com --name 'Your Name' --preset service-desk"
  # Where to pull the server image from on your own machine.
  bootstrap_image = (var.image.registry_type == "DOCR" ? "registry.digitalocean.com/<your-registry>/huxley:${var.image.tag}"
    : var.image.registry_type == "GHCR" ? "ghcr.io/${var.image.registry}/huxley:${var.image.tag}"
  : "${var.image.registry}/huxley:${var.image.tag}")
}

output "bootstrap" {
  description = "Set the instance up once, after it's running: it prints the first user's password."
  # The server image is distroless (no shell), so App Platform's console
  # can't run it: bootstrap runs from your machine, with the app's database
  # login and key, while the database firewall lets your address in.
  value = var.shape == "app_platform" ? join("\n", [
    "# 1. Let your address reach the database (Docker and doctl needed):",
    "doctl databases firewalls append ${digitalocean_database_cluster.main[0].id} --rule ip_addr:<your public IP>",
    "# 2. Set the instance up (for DOCR, doctl registry login first):",
    "docker run --rm -e HUXLEY_DATABASE__URL=\"$(terraform output -raw database_url)\" -e HUXLEY_CRYPTO__KEK=\"$(terraform output -raw kek)\" ${local.bootstrap_image} ${local.bootstrap_args}",
    "# 3. Shut your address out again: find the ip_addr rule's UUID, then remove it:",
    "doctl databases firewalls list ${digitalocean_database_cluster.main[0].id}",
    "doctl databases firewalls remove ${digitalocean_database_cluster.main[0].id} --uuid <rule UUID>",
  ]) : "ssh root@${digitalocean_droplet.compose[0].ipv4_address} 'cd /opt/huxley/deploy/compose && docker compose exec huxley huxley admin bootstrap --org-name \"Your Company\" --email you@example.com --name \"Your Name\" --preset service-desk'"
}

output "database_url" {
  description = "App Platform: the app's database login, for running admin commands from your machine (see bootstrap)."
  value = local.app ? format("postgresql://%s:%s@%s:%d/%s?sslmode=require",
    digitalocean_database_user.huxley[0].name,
    urlencode(digitalocean_database_user.huxley[0].password),
    digitalocean_database_cluster.main[0].host,
    digitalocean_database_cluster.main[0].port,
  digitalocean_database_db.huxley[0].name) : null
  sensitive = true
}

output "kek" {
  description = "The key-encryption key (App Platform). Back it up with the database: encrypted data can't be recovered without it."
  value       = random_bytes.kek.base64
  sensitive   = true
}
