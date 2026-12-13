# Throwaway FTP test server for `scripts/ftps-docker.ps1`: vsftpd with
# explicit FTPS plus plain FTP on port 21 and implicit FTPS on port 990.
# The CA and server certificate are made at build time and are for tests
# only. No volumes: the container keeps nothing.
FROM alpine:3

RUN apk add --no-cache vsftpd openssl \
    && mkdir -p /etc/vsftpd/tls /srv/ftp /var/run/vsftpd/empty \
    && cd /etc/vsftpd/tls \
    && openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -days 3650 \
        -subj "/CN=Rift test CA" -keyout ca.key -out ca.pem \
        -addext "basicConstraints=critical,CA:TRUE" \
        -addext "keyUsage=critical,keyCertSign,cRLSign" \
    && openssl req -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes \
        -subj "/CN=127.0.0.1" -keyout server.key -out server.csr \
    && printf 'subjectAltName=IP:127.0.0.1,DNS:localhost\nbasicConstraints=CA:FALSE\nextendedKeyUsage=serverAuth\n' > ext.cnf \
    && openssl x509 -req -in server.csr -CA ca.pem -CAkey ca.key -CAcreateserial \
        -days 3650 -extfile ext.cnf -out server.pem \
    && rm ca.key server.csr ext.cnf \
    && chmod 600 server.key \
    && adduser -D -h /srv/ftp alice \
    && echo "alice:s3cret" | chpasswd \
    && chown alice:alice /srv/ftp

COPY vsftpd-explicit.conf vsftpd-implicit.conf entrypoint.sh /etc/vsftpd/
RUN chmod 755 /etc/vsftpd/entrypoint.sh

EXPOSE 21 990 21100-21119
ENTRYPOINT ["/etc/vsftpd/entrypoint.sh"]
