output "static_public_ip" {
  description = "Static Elastic IP attached to the EC2 instance"
  value       = aws_eip.static_ip.public_ip
}

output "instance_id" {
  description = "EC2 instance ID"
  value       = aws_instance.app_host.id
}

output "instance_type" {
  description = "Provisioned EC2 instance type"
  value       = aws_instance.app_host.instance_type
}

output "assessment_ecr_repo_url" {
  description = "ECR repository URL for prebuilt assessment container images"
  value       = aws_ecr_repository.assessment_env.repository_url
}

output "platform_ecr_repo_url" {
  description = "ECR repository URL for platform runtime bundle"
  value       = aws_ecr_repository.platform.repository_url
}

output "recruiter_url" {
  value = "http://${aws_eip.static_ip.public_ip}:5173"
}

output "candidate_url" {
  value = "http://${aws_eip.static_ip.public_ip}:5174"
}

output "practice_url" {
  value = "http://${aws_eip.static_ip.public_ip}:5175"
}

output "ssh_command" {
  value = "ssh -i ~/.ssh/cloud-ide-ec2 ec2-user@${aws_eip.static_ip.public_ip}"
}

output "ssm_command" {
  value = "aws ssm start-session --target ${aws_instance.app_host.id} --region ${var.aws_region}"
}
