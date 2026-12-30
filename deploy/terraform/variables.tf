variable "aws_region" {
  type        = string
  description = "AWS region for EC2 and ECR deployment"
  default     = "ap-south-1"
}

variable "project_name" {
  type        = string
  description = "Resource prefix for tags and naming"
  default     = "cloud-ide-assessment"
}

variable "instance_type" {
  type        = string
  description = "EC2 instance type (c7g.large = 2 vCPU, 4 GiB RAM, Graviton3 arm64)"
  default     = "c7g.large"
}

variable "root_volume_size_gb" {
  type        = number
  description = "Root EBS gp3 volume size in GiB"
  default     = 30
}

variable "allowed_ssh_cidr" {
  type        = string
  description = "CIDR block allowed for SSH access on port 22"
  default     = "223.235.99.219/32"
}

variable "allowed_web_cidrs" {
  type        = list(string)
  description = "CIDR blocks allowed to reach HTTP portals and APIs"
  default     = ["0.0.0.0/0"]
}

variable "ssh_public_key_path" {
  type        = string
  description = "Local path to ED25519 SSH public key"
  default     = "~/.ssh/cloud-ide-ec2.pub"
}

variable "assessment_image_tags" {
  type        = list(string)
  description = "Prebuilt assessment image tags stored in ECR to pre-pull onto the host"
  default = [
    "node22-52917655da28",
    "py312-9a898f4cb3f4",
    "py312-232b59501735",
    "cpp17-e808772df9b9",
    "nodemongo22-68dd7312a1a1",
    "nodemongo22-c55ea7525115",
    "nodemongo22-cf2b03c9b15e",
    "java17-db4520c12b46",
    "java17-ee50bd660024"
  ]
}

variable "platform_image_tag" {
  type        = string
  description = "Tag of the platform bundle image in ECR"
  default     = "v12"
}
