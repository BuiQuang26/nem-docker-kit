# Local test host for NEM Docker Kit: sshd + Docker (docker-in-docker).
# Dev only. Never expose it beyond 127.0.0.1.
FROM docker:dind

RUN apk add --no-cache openssh-server iproute2-tc \
 && (getent group docker >/dev/null || addgroup -S docker) \
 && adduser -D -s /bin/sh deploy \
 && addgroup deploy docker \
 # adduser -D locks the account ("!"), which sshd refuses even for keys.
 && sed -i 's/^deploy:!/deploy:*/' /etc/shadow \
 && { \
      echo 'PasswordAuthentication no'; \
      echo 'KbdInteractiveAuthentication no'; \
      echo 'PermitRootLogin no'; \
      echo 'ClientAliveInterval 30'; \
    } >> /etc/ssh/sshd_config

COPY entrypoint.sh /usr/local/bin/test-server-entrypoint.sh
COPY seed /seed
RUN chmod +x /usr/local/bin/test-server-entrypoint.sh /seed/seed.sh

EXPOSE 22
ENTRYPOINT ["/usr/local/bin/test-server-entrypoint.sh"]
CMD []
