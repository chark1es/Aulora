# The two readers the edits are checked with, each from its publisher and held
# to a hash: PDFium through pypdfium2 (the wheel carries the PDFium that
# pdfium-binaries builds) and qpdf's own Linux build. Test only; nothing here
# ships.
FROM mirror.gcr.io/library/python@sha256:e7eb637a371cde6969075753238611dfda78dc9eeea4b5790708ebf4f1addee7

ADD --checksum=sha256:97a6a97d983827e9e89694b02936c41bd832af0646a7dd0058825cb4f6da4f04 \
    https://github.com/qpdf/qpdf/releases/download/v12.4.4/qpdf-12.4.4-bin-linux-x86_64.zip /tmp/qpdf.zip
ADD --checksum=sha256:0e3db86fab2a61f32fee081bad893fd7935bf2ff48f1dadd4d38d53d27058e75 \
    https://files.pythonhosted.org/packages/20/28/d021e6719da9ebceb75703cf14f7a497aca52e6540061cee6c3194108fd5/pypdfium2-5.16.0-py3-none-manylinux_2_17_x86_64.manylinux2014_x86_64.whl \
    /tmp/pypdfium2-5.16.0-py3-none-manylinux_2_17_x86_64.manylinux2014_x86_64.whl
COPY unpack.py /tmp/unpack.py

RUN python -I /tmp/unpack.py /tmp/qpdf.zip /opt/qpdf \
    && pip install --no-cache-dir --no-deps --no-index /tmp/*.whl \
    && rm /tmp/*.whl /tmp/qpdf.zip /tmp/unpack.py \
    && /opt/qpdf/bin/qpdf --version
